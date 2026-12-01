//! RobloxExplorer for Windows 11.
//!
//! The app itself is the wasm build of `crates/rbx_explorer` and its page
//! (`crates/rbx_explorer/web`), embedded in this exe and shown in a WebView2
//! window. The page talks to its host through `window.Android`, the bridge
//! the Android app provides; here a small script defines the same object
//! and forwards every call over wry's IPC channel, so the page needs no
//! Windows-specific code:
//!
//! - `pick`, `openRecent`: the system Open dialog / a recent file, read here
//!   and served to the page at `/doc/current` (`rbxOpenFromHost`);
//! - `saveBegin`/`saveChunk`/`saveCommit`: the file the page built, written
//!   back where it came from or through the Save dialog (`rbxSaved`);
//! - `recents`: kept in `%APPDATA%\RobloxExplorer\recents.json`;
//! - `setBars`: the title bar follows the light/dark theme.
//!
//! Signing in to Roblox (the Android app's `cloud*` calls) is not in this
//! version: the page shows the cloud card as unavailable.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::{json, Value};
use tao::dpi::LogicalSize;
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy};
use tao::window::{Theme, Window, WindowBuilder};
use wry::http::{header::CONTENT_TYPE, Request, Response, StatusCode};
use wry::{DragDropEvent, WebContext, WebView, WebViewBuilder};

const INDEX: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/index.html");
const STYLE: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/style.css");
const GLUE: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/pkg/rbx_explorer.js");
const WASM: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/pkg/rbx_explorer_bg.wasm");
const FONT: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");
// Type checking and formatting (scripts/fetch-luau-tools.mjs puts these in
// place when the page is built).
const LUAU_PAGE: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/luau.js");
const LUAU_GLUE: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/pkg/luau/analysis.js");
const LUAU_WASM: &[u8] =
    include_bytes!("../../../crates/rbx_explorer/web/pkg/luau/luau_analysis_wasm_bg.wasm");
const LUAU_DEFS: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/pkg/luau/roblox.d.luau");
const STYLUA_GLUE: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/pkg/luau/stylua.js");
const STYLUA_WASM: &[u8] =
    include_bytes!("../../../crates/rbx_explorer/web/pkg/luau/stylua_lib_bg.wasm");

const TITLE: &str = "RobloxExplorer";
const EXTENSIONS: [&str; 4] = ["rbxl", "rbxm", "rbxlx", "rbxmx"];
/// Scripts on their own (as Rojo and editors keep them).
const SCRIPT_EXTENSIONS: [&str; 2] = ["lua", "luau"];
const MAX_RECENTS: usize = 12;

/// The page's bridge: `window.Android`, forwarding to [`Host::handle`].
const BRIDGE: &str = r#"
(() => {
  // A computer: the page lays out Explorer, scripts and Properties side by
  // side (when the window is wide enough).
  window.RBX_DESKTOP = true;
  const send = (cmd, ...args) => window.ipc.postMessage(JSON.stringify({ cmd, args }));
  const copyText = (text) => {
    const area = document.createElement("textarea");
    area.value = text;
    area.style.position = "fixed";
    area.style.opacity = "0";
    document.body.appendChild(area);
    area.select();
    try { document.execCommand("copy"); } catch (e) {}
    area.remove();
  };
  window.__rbxRecents = __RECENTS__;
  window.Android = {
    pick: () => send("pick"),
    saveBegin: () => send("saveBegin"),
    saveChunk: (chunk) => send("saveChunk", chunk),
    saveCommit: (name, overwrite) => send("saveCommit", String(name), !!overwrite),
    recents: () => window.__rbxRecents,
    openRecent: (id) => send("openRecent", String(id)),
    setBars: (dark) => send("setBars", !!dark),
    setBarsColor: (dark, color) => send("setBars", !!dark, String(color)),
    setLang: (code) => send("setLang", String(code)),
    copy: (text) => {
      if (navigator.clipboard) navigator.clipboard.writeText(text).catch(() => copyText(text));
      else copyText(text);
    },
    // Back on the start screen closes the Android app; a desktop window
    // stays open (Esc must not quit).
    exit: () => {},
    ready: () => send("ready"),
    openUrl: (url) => send("openUrl", String(url)),
    // No Roblox sign-in on Windows yet: "unavailable" for the page.
    cloudState: () => "{}",
    cloudConnect() {}, cloudDisconnect() {}, cloudRefresh() {}, cloudAddPlace() {},
    cloudOpen() {}, cloudUpload() {}, cloudLogin() {}, cloudConnectCookie() {},
    cloudSwitch() {}, cloudGroup() {}, cloudAttachKey() {}, cloudDetachKey() {},
  };
})();
"#;

enum UserEvent {
    Ipc(String),
    Drop(PathBuf),
}

struct Host {
    window: Window,
    webview: Option<WebView>,
    /// The open document's bytes, served at `/doc/current`.
    doc: Arc<Mutex<Vec<u8>>>,
    /// Where the open document lives, for saving over it.
    path: Option<PathBuf>,
    /// A save the page is sending in base64 chunks.
    staged: Vec<u8>,
    recents: Vec<Value>,
    recents_file: Option<PathBuf>,
    /// A file named on the command line ("Open with"), opened once the
    /// page is ready.
    startup: Option<PathBuf>,
    english: bool,
    /// The window is minimised, and WebView2 was told the page is hidden.
    hidden: bool,
}

fn main() {
    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let icon = window_icon();
    let window = WindowBuilder::new()
        .with_title(TITLE)
        .with_inner_size(LogicalSize::new(1180.0, 800.0))
        .with_min_inner_size(LogicalSize::new(480.0, 520.0))
        .with_window_icon(icon)
        .build(&event_loop)
        .expect("could not open the window");

    let config = config_dir();
    let recents_file = config.as_ref().map(|dir| dir.join("recents.json"));
    let recents = recents_file
        .as_ref()
        .and_then(|file| std::fs::read_to_string(file).ok())
        .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
        .unwrap_or_default();

    let english = !std::env::var("LANG")
        .unwrap_or_default()
        .to_ascii_lowercase()
        .starts_with("ru");
    let mut host = Host {
        window,
        webview: None,
        doc: Arc::new(Mutex::new(Vec::new())),
        path: None,
        staged: Vec::new(),
        recents,
        recents_file,
        startup: std::env::args_os().nth(1).map(PathBuf::from),
        english,
        hidden: false,
    };

    // WebView2 keeps the page's storage (settings, theme) here.
    let mut context = WebContext::new(local_data_dir().map(|dir| dir.join("WebView2")));
    let bridge = BRIDGE.replace(
        "__RECENTS__",
        &serde_json::to_string(&recents_json(&host.recents)).unwrap_or_else(|_| "\"[]\"".into()),
    );
    let doc = host.doc.clone();
    let ipc_proxy = proxy.clone();
    let drop_proxy: EventLoopProxy<UserEvent> = proxy;
    let builder = WebViewBuilder::new_with_web_context(&mut context)
        .with_initialization_script(bridge)
        .with_custom_protocol("app".into(), move |_id, request| serve(&doc, &request))
        .with_ipc_handler(move |request: Request<String>| {
            let _ = ipc_proxy.send_event(UserEvent::Ipc(request.body().clone()));
        })
        .with_drag_drop_handler(move |event| {
            if let DragDropEvent::Drop { paths, .. } = event {
                if let Some(path) = paths.into_iter().next() {
                    let _ = drop_proxy.send_event(UserEvent::Drop(path));
                }
                return true;
            }
            // Enter/Over/Leave: handled, so WebView2 does not navigate to
            // the dropped file.
            true
        })
        .with_navigation_handler(|url| {
            url.starts_with("https://app.localhost") || url.starts_with("http://app.localhost")
        })
        .with_devtools(cfg!(debug_assertions))
        .with_background_color((247, 251, 241, 255));
    #[cfg(windows)]
    let builder = {
        use wry::WebViewBuilderExtWindows;
        // https: a secure context (clipboard), and the same origin every run
        // so the page's settings stay.
        builder.with_https_scheme(true)
    };
    let webview = builder
        .with_url(app_url())
        .build(&host.window)
        .expect("could not start WebView2");
    host.webview = Some(webview);

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        // Keep the context alive as long as the webview.
        let _keep = &context;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => *control_flow = ControlFlow::Exit,
            // Minimised: WebView2 hides the page (it pauses its animations
            // and timers, and the page skips type checks), as a browser
            // does for a background tab.
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => host.follow_minimised(),
            Event::UserEvent(UserEvent::Ipc(message)) => host.handle(&message),
            Event::UserEvent(UserEvent::Drop(path)) => host.open_path(&path),
            _ => {}
        }
    });
}

fn app_url() -> String {
    if cfg!(windows) {
        "https://app.localhost/index.html".into()
    } else {
        "app://localhost/index.html".into()
    }
}

/// The embedded page and the open document.
fn serve(doc: &Arc<Mutex<Vec<u8>>>, request: &Request<Vec<u8>>) -> Response<Cow<'static, [u8]>> {
    let path = request.uri().path();
    let (body, kind): (Cow<'static, [u8]>, &str) = match path {
        "/" | "/index.html" => (Cow::Borrowed(INDEX), "text/html; charset=utf-8"),
        "/style.css" => (Cow::Borrowed(STYLE), "text/css; charset=utf-8"),
        "/pkg/rbx_explorer.js" => (Cow::Borrowed(GLUE), "text/javascript; charset=utf-8"),
        "/pkg/rbx_explorer_bg.wasm" => (Cow::Borrowed(WASM), "application/wasm"),
        "/pkg/JetBrainsMono-Regular.ttf" => (Cow::Borrowed(FONT), "font/ttf"),
        "/luau.js" => (Cow::Borrowed(LUAU_PAGE), "text/javascript; charset=utf-8"),
        "/pkg/luau/analysis.js" => (Cow::Borrowed(LUAU_GLUE), "text/javascript; charset=utf-8"),
        "/pkg/luau/luau_analysis_wasm_bg.wasm" => (Cow::Borrowed(LUAU_WASM), "application/wasm"),
        "/pkg/luau/roblox.d.luau" => (Cow::Borrowed(LUAU_DEFS), "text/plain; charset=utf-8"),
        "/pkg/luau/stylua.js" => (Cow::Borrowed(STYLUA_GLUE), "text/javascript; charset=utf-8"),
        "/pkg/luau/stylua_lib_bg.wasm" => (Cow::Borrowed(STYLUA_WASM), "application/wasm"),
        // Handed over, not copied: the page asks once per file and keeps
        // what it parsed, so the exe needn't hold a second copy.
        "/doc/current" => (
            Cow::Owned(
                doc.lock()
                    .map(|mut bytes| std::mem::take(&mut *bytes))
                    .unwrap_or_default(),
            ),
            "application/octet-stream",
        ),
        _ => {
            return Response::builder()
                .status(StatusCode::NOT_FOUND)
                .body(Cow::Borrowed(&b"not found"[..]))
                .unwrap_or_else(|_| Response::new(Cow::Borrowed(&b""[..])));
        }
    };
    Response::builder()
        .header(CONTENT_TYPE, kind)
        .header("Cache-Control", "no-store")
        .body(body)
        .unwrap_or_else(|_| Response::new(Cow::Borrowed(&b""[..])))
}

impl Host {
    fn tr<'a>(&self, ru: &'a str, en: &'a str) -> &'a str {
        if self.english {
            en
        } else {
            ru
        }
    }

    fn js(&self, script: &str) {
        if let Some(webview) = &self.webview {
            let _ = webview.evaluate_script(script);
        }
    }

    fn follow_minimised(&mut self) {
        let minimised = self.window.is_minimized();
        if minimised != self.hidden {
            self.hidden = minimised;
            if let Some(webview) = &self.webview {
                let _ = webview.set_visible(!minimised);
            }
        }
    }

    fn handle(&mut self, message: &str) {
        let Ok(mut value) = serde_json::from_str::<Value>(message) else {
            return;
        };
        // Taken, not cloned: a save chunk is a large string.
        let args = match value.get_mut("args").map(Value::take) {
            Some(Value::Array(args)) => args,
            _ => Vec::new(),
        };
        let cmd = value["cmd"].as_str().unwrap_or_default();
        let text = |index: usize| {
            args.get(index)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let flag = |index: usize| args.get(index).and_then(Value::as_bool).unwrap_or(false);
        match cmd {
            "ready" => {
                if let Some(path) = self.startup.take() {
                    self.open_path(&path);
                }
            }
            "pick" => {
                let all: Vec<&str> = EXTENSIONS
                    .iter()
                    .chain(&SCRIPT_EXTENSIONS)
                    .copied()
                    .collect();
                let picked = rfd::FileDialog::new()
                    .set_title(self.tr(
                        "Открыть место, модель или скрипт",
                        "Open a place, model or script",
                    ))
                    .add_filter(
                        self.tr("Roblox и скрипты Luau", "Roblox and Luau scripts"),
                        &all,
                    )
                    .add_filter("Roblox", &EXTENSIONS)
                    .add_filter("Luau", &SCRIPT_EXTENSIONS)
                    .pick_file();
                if let Some(path) = picked {
                    self.open_path(&path);
                }
            }
            "openRecent" => {
                let path = PathBuf::from(text(0));
                if path.is_file() {
                    self.open_path(&path);
                } else {
                    let id = text(0);
                    self.recents
                        .retain(|recent| recent["id"].as_str() != Some(id.as_str()));
                    self.store_recents();
                    let message = self
                        .tr("Файл больше не найден", "The file is gone")
                        .to_string();
                    self.js(&format!("rbxOpenFailed({})", quote(&message)));
                }
            }
            "saveBegin" => self.staged.clear(),
            "saveChunk" => {
                let chunk = args.first().and_then(Value::as_str).unwrap_or_default();
                let _ =
                    base64::engine::general_purpose::STANDARD.decode_vec(chunk, &mut self.staged);
            }
            "saveCommit" => self.save(&text(0), flag(1)),
            "setBars" => {
                let theme = if flag(0) { Theme::Dark } else { Theme::Light };
                self.window.set_theme(Some(theme));
            }
            "setLang" => self.english = text(0) == "en",
            "openUrl" => {
                let url = text(0);
                if url.starts_with("https://") || url.starts_with("http://") {
                    open_url(&url);
                }
            }
            _ => {}
        }
    }

    fn open_path(&mut self, path: &Path) {
        let name = file_name(path);
        match std::fs::read(path) {
            Ok(bytes) => {
                let size = bytes.len();
                if let Ok(mut doc) = self.doc.lock() {
                    *doc = bytes;
                }
                self.path = Some(path.to_path_buf());
                self.window.set_title(&format!("{name} — {TITLE}"));
                self.remember(path, &name, size);
                self.js(&format!("rbxOpenFromHost({}, true)", quote(&name)));
            }
            Err(err) => {
                let message = format!(
                    "{}: {err}",
                    self.tr("Не удалось открыть файл", "Couldn't open the file")
                );
                self.js(&format!("rbxOpenFailed({})", quote(&message)));
            }
        }
    }

    fn save(&mut self, name: &str, overwrite: bool) {
        let bytes = std::mem::take(&mut self.staged);
        let target = if overwrite { self.path.clone() } else { None }.or_else(|| {
            let extension = Path::new(name)
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("rbxl")
                .to_ascii_lowercase();
            let mut dialog = rfd::FileDialog::new()
                .set_title(self.tr("Сохранить копию", "Save a copy"))
                .set_file_name(name)
                .add_filter(
                    if SCRIPT_EXTENSIONS.contains(&extension.as_str()) {
                        "Luau"
                    } else {
                        "Roblox"
                    },
                    &[extension.as_str()],
                );
            if let Some(dir) = self.path.as_ref().and_then(|p| p.parent()) {
                dialog = dialog.set_directory(dir);
            }
            dialog.save_file()
        });
        let Some(target) = target else {
            self.js("rbxSaved(false, '', '', false)");
            return;
        };
        match std::fs::write(&target, &bytes) {
            Ok(()) => {
                let saved = file_name(&target);
                self.path = Some(target.clone());
                self.window.set_title(&format!("{saved} — {TITLE}"));
                self.remember(&target, &saved, bytes.len());
                self.js(&format!("rbxSaved(true, {}, '', true)", quote(&saved)));
            }
            Err(err) => {
                let message = format!(
                    "{}: {err}",
                    self.tr("Не удалось записать файл", "Couldn't write the file")
                );
                self.js(&format!("rbxSaved(false, '', {}, false)", quote(&message)));
            }
        }
    }

    /// Puts `path` first in the recent list and tells the page.
    fn remember(&mut self, path: &Path, name: &str, size: usize) {
        let id = path.to_string_lossy().to_string();
        self.recents
            .retain(|recent| recent["id"].as_str() != Some(id.as_str()));
        let time = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0);
        self.recents.insert(
            0,
            json!({ "id": id, "name": name, "size": size, "time": time }),
        );
        self.recents.truncate(MAX_RECENTS);
        self.store_recents();
    }

    fn store_recents(&self) {
        let list = recents_json(&self.recents);
        if let Some(file) = &self.recents_file {
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(file, &list);
        }
        self.js(&format!(
            "window.__rbxRecents = {}; window.rbxRecentsChanged && rbxRecentsChanged()",
            quote(&list)
        ));
    }
}

fn recents_json(recents: &[Value]) -> String {
    serde_json::to_string(recents).unwrap_or_else(|_| "[]".into())
}

/// `text` as a JavaScript string literal.
fn quote(text: &str) -> String {
    serde_json::to_string(text)
        .unwrap_or_else(|_| "\"\"".into())
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

fn file_name(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string())
}

fn config_dir() -> Option<PathBuf> {
    std::env::var_os("APPDATA")
        .or_else(|| std::env::var_os("HOME"))
        .map(|dir| PathBuf::from(dir).join("RobloxExplorer"))
}

fn local_data_dir() -> Option<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .map(|dir| PathBuf::from(dir).join("RobloxExplorer"))
        .or_else(config_dir)
}

fn open_url(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", url])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn();
    }
    #[cfg(not(windows))]
    {
        let _ = std::process::Command::new("xdg-open").arg(url).spawn();
    }
}

fn window_icon() -> Option<tao::window::Icon> {
    #[cfg(windows)]
    {
        use tao::platform::windows::IconExtWindows;
        tao::window::Icon::from_resource(1, None).ok()
    }
    #[cfg(not(windows))]
    {
        None
    }
}
