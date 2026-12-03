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
//! - `setBars`: the title bar follows the light/dark theme;
//! - `cloud*`: the Roblox accounts, as on Android ([`cloud`], [`roblox`]):
//!   API keys, or a sign-in on roblox.com in a second window whose
//!   `.ROBLOSECURITY` cookie is kept (DPAPI-sealed, [`vault`]);
//! - `git`: GitHub projects ([`scm`], [`project`]): a place as a folder
//!   with its scripts as Rojo files, a GitHub repository, commits, pulls,
//!   `rojo serve` and `wally install` ([`tools`] fetches the tools).
//!
//! Network calls and tools run on their own threads; what they bring back
//! reaches the window as a [`UserEvent::Run`] job.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod cloud;
mod github;
mod lang;
mod local;
mod net;
mod proc;
mod project;
mod roblox;
mod scm;
mod tools;
mod vault;

use std::borrow::Cow;
use std::io::BufRead;
use std::path::{Path, PathBuf};
use std::process::{Child, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use base64::Engine as _;
use serde_json::{json, Value};
use tao::dpi::LogicalSize;
use tao::event::{Event, StartCause, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder, EventLoopProxy, EventLoopWindowTarget};
use tao::window::{Theme, Window, WindowBuilder};
use wry::http::{header::CONTENT_TYPE, Request, Response, StatusCode};
use wry::{DragDropEvent, PageLoadEvent, WebContext, WebView, WebViewBuilder};

const INDEX: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/index.html");
const STYLE: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/style.css");
const GLUE: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/pkg/rbx_explorer.js");
const WASM: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/pkg/rbx_explorer_bg.wasm");
const FONT: &[u8] = include_bytes!("../../../assets/fonts/JetBrainsMono-Regular.ttf");
// Type checking and formatting (scripts/fetch-luau-tools.mjs puts these in
// place when the page is built).
const LUAU_PAGE: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/luau.js");
const LUAU_WASM: &[u8] =
    include_bytes!("../../../crates/rbx_explorer/web/pkg/luau/luau-check.wasm");
const LUA_WASM: &[u8] = include_bytes!("../../../crates/rbx_explorer/web/pkg/luau/lua-check.wasm");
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
    // The Roblox accounts (the host keeps the state current in
    // `__rbxCloud`; the page reads it synchronously).
    cloudState: () => window.__rbxCloud || "{}",
    cloudConnect: (key) => send("cloudConnect", String(key)),
    cloudDisconnect: () => send("cloudDisconnect"),
    cloudRefresh: () => send("cloudRefresh"),
    cloudAddPlace: (place) => send("cloudAddPlace", String(place)),
    cloudOpen: (universe, place, name) => send("cloudOpen", String(universe), String(place), String(name)),
    cloudUpload: (universe, place, xml, publish) =>
      send("cloudUpload", String(universe), String(place), !!xml, !!publish, "", ""),
    cloudUploadNotes: (universe, place, xml, publish, title, notes) =>
      send("cloudUpload", String(universe), String(place), !!xml, !!publish, String(title || ""), String(notes || "")),
    cloudLogin: () => send("cloudLogin"),
    cloudConnectCookie: (cookie) => send("cloudConnectCookie", String(cookie)),
    cloudSwitch: (id) => send("cloudSwitch", String(id)),
    cloudGroup: (id) => send("cloudGroup", String(id)),
    cloudAttachKey: (key) => send("cloudAttachKey", String(key)),
    cloudDetachKey: () => send("cloudDetachKey"),
    // Local copies of Roblox places (`__rbxLocal` is their list).
    localSaves: () => window.__rbxLocal || "[]",
    localSave: (universe, place, name) => send("localSave", String(universe), String(place), String(name)),
    localOpen: (universe, place) => send("localOpen", String(universe), String(place)),
    localDiscard: (place) => send("localDiscard", String(place)),
    // GitHub projects (`__rbxGit` is their state).
    gitState: () => window.__rbxGit || "{}",
    gitCall: (cmd, arg) => send("git", String(cmd), String(arg ?? "")),
  };
  window.__rbxCloud = __CLOUD__;
  window.__rbxGit = __GIT__;
  window.__rbxLocal = __LOCAL__;
})();
"#;

/// Work finished on another thread, to apply on the window's.
type Job = Box<dyn FnOnce(&mut Host) + Send>;

enum UserEvent {
    Ipc(String),
    Drop(PathBuf),
    Run(Job),
    /// The Roblox sign-in window loaded a page: signed in yet?
    LoginLoaded,
}

/// The roblox.com sign-in window.
struct Login {
    // Dropped in this order: the page before its context and window.
    webview: WebView,
    _context: WebContext,
    window: Window,
}

/// GitHub and the open project.
struct Scm {
    github: Option<github::Account>,
    github_file: Option<PathBuf>,
    /// What a running step is doing (empty: idle).
    busy: String,
    error: String,
    project: Option<project::Project>,
    /// The project a place opened from Roblox is connected to.
    linked: Option<Value>,
    repos: Option<Vec<Value>>,
    root: PathBuf,
    /// Whether Git Credential Manager is there (browser sign-in), once known.
    gcm: Option<bool>,
    serve: Option<Child>,
    port: u16,
    cancel: tools::Cancel,
    /// `projects.json`: the projects opened here.
    index: Option<PathBuf>,
}

impl Scm {
    /// The projects opened here whose folders are still there.
    fn recent_projects(&self) -> Vec<Value> {
        let Some(file) = &self.index else {
            return Vec::new();
        };
        project::load_index(file)
            .into_iter()
            .filter(|p| {
                p.get("dir")
                    .and_then(Value::as_str)
                    .is_some_and(|dir| Path::new(dir).is_dir())
            })
            .take(8)
            .collect()
    }

    fn json(&self) -> String {
        let project = self.project.as_ref().map(|p| {
            let mut value = p.to_json();
            value["serving"] = json!(self.serve.is_some());
            value["port"] = json!(self.port);
            value
        });
        json!({
            "available": true,
            "busy": self.busy,
            "error": self.error,
            "github": self.github.as_ref().map(|a| json!({ "login": a.login, "name": a.name, "source": a.source })),
            "gcm": self.gcm,
            "root": self.root.display().to_string(),
            "project": project,
            "linked": self.linked,
            "repos": self.repos,
            "projects": self.recent_projects(),
        })
        .to_string()
    }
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
    proxy: EventLoopProxy<UserEvent>,
    config: Option<PathBuf>,
    tools_dir: PathBuf,
    cloud: cloud::Cloud,
    login: Option<Login>,
    /// The Roblox place the open document came from.
    cloud_place: Option<(String, String)>,
    scm: Scm,
    /// Local copies of Roblox places, until they reach Roblox.
    local: local::Store,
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
    lang::set_english(english);
    let github_file = github::account_file(config.as_ref());
    let root = config
        .as_ref()
        .and_then(|dir| std::fs::read_to_string(dir.join("projects-root.txt")).ok())
        .map(|text| PathBuf::from(text.trim()))
        .filter(|path| !path.as_os_str().is_empty())
        .unwrap_or_else(scm::default_root);
    let scm = Scm {
        github: github_file.as_deref().and_then(github::Account::load),
        github_file,
        busy: String::new(),
        error: String::new(),
        project: None,
        linked: None,
        repos: None,
        root,
        gcm: None,
        serve: None,
        port: 34872,
        cancel: Arc::new(Mutex::new(None)),
        index: config.as_ref().map(|dir| dir.join("projects.json")),
    };
    let cloud = cloud::Cloud {
        accounts: cloud::Accounts::load(config.as_ref()),
        ..cloud::Cloud::default()
    };
    let tools_dir = local_data_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("tools");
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
        proxy: proxy.clone(),
        config: config.clone(),
        tools_dir,
        cloud,
        login: None,
        cloud_place: None,
        scm,
        local: local::Store::new(
            local_data_dir()
                .unwrap_or_else(std::env::temp_dir)
                .join("local"),
        ),
    };

    // WebView2 keeps the page's storage (settings, theme) here.
    let mut context = WebContext::new(local_data_dir().map(|dir| dir.join("WebView2")));
    let bridge = BRIDGE
        .replace(
            "__RECENTS__",
            &serde_json::to_string(&recents_json(&host.recents))
                .unwrap_or_else(|_| "\"[]\"".into()),
        )
        .replace("__CLOUD__", &quote(&host.cloud.state_json()))
        .replace("__GIT__", &quote(&host.scm.json()))
        .replace("__LOCAL__", &quote(&host.local.json()));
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

    host.check_tools();

    event_loop.run(move |event, target, control_flow| {
        // While the sign-in window is open, look for the session every
        // second too (not every sign-in step loads a new page).
        *control_flow = if host.login.is_some() {
            ControlFlow::WaitUntil(Instant::now() + Duration::from_secs(1))
        } else {
            ControlFlow::Wait
        };
        // Keep the context alive as long as the webview.
        let _keep = &context;
        match event {
            Event::NewEvents(StartCause::ResumeTimeReached { .. }) => host.login_check(),
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                window_id,
                ..
            } => {
                if host
                    .login
                    .as_ref()
                    .is_some_and(|l| l.window.id() == window_id)
                {
                    host.login = None;
                } else {
                    host.stop_serve();
                    *control_flow = ControlFlow::Exit;
                }
            }
            // Minimised: WebView2 hides the page (it pauses its animations
            // and timers, and the page skips type checks), as a browser
            // does for a background tab.
            Event::WindowEvent {
                event: WindowEvent::Resized(_),
                ..
            } => host.follow_minimised(),
            Event::UserEvent(UserEvent::Ipc(message)) => host.handle(&message, target),
            Event::UserEvent(UserEvent::Drop(path)) => host.open_path(&path),
            Event::UserEvent(UserEvent::Run(job)) => job(&mut host),
            Event::UserEvent(UserEvent::LoginLoaded) => host.login_check(),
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
        "/pkg/luau/luau-check.wasm" => (Cow::Borrowed(LUAU_WASM), "application/wasm"),
        "/pkg/luau/lua-check.wasm" => (Cow::Borrowed(LUA_WASM), "application/wasm"),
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

    fn handle(&mut self, message: &str, target: &EventLoopWindowTarget<UserEvent>) {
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
                self.push_cloud();
                self.push_scm();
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
            "setLang" => {
                self.english = text(0) == "en";
                lang::set_english(self.english);
            }
            "openUrl" => {
                let url = text(0);
                if url.starts_with("https://") || url.starts_with("http://") {
                    open_url(&url);
                }
            }
            "cloudConnect" => self.cloud_connect(cloud::KIND_KEY, text(0).trim().to_string()),
            "cloudConnectCookie" => {
                self.cloud_connect(cloud::KIND_COOKIE, roblox::clean_cookie(&text(0)))
            }
            "cloudDisconnect" => {
                if let Some(id) = self.cloud.accounts.active().map(|a| a.id.clone()) {
                    self.cloud.accounts.remove(&id);
                }
                self.cloud.error.clear();
                self.push_cloud();
            }
            "cloudSwitch" => {
                self.cloud.accounts.set_active(&text(0));
                self.cloud.error.clear();
                self.push_cloud();
            }
            "cloudRefresh" => self.cloud_refresh(None),
            "cloudAddPlace" => self.cloud_refresh(Some(text(0))),
            "cloudGroup" => self.cloud_group(text(0)),
            "cloudAttachKey" => self.cloud_attach_key(text(0).trim().to_string()),
            "cloudDetachKey" => {
                if let Some(id) = self.cloud.accounts.active().map(|a| a.id.clone()) {
                    if let Some(account) = self.cloud.accounts.find_mut(&id) {
                        account.key.clear();
                        account.key_info = json!({});
                    }
                    self.cloud.accounts.save();
                }
                self.push_cloud();
            }
            "cloudLogin" => self.open_login(target),
            "cloudOpen" => self.cloud_open(text(0), text(1), text(2)),
            "cloudUpload" => {
                let bytes = std::mem::take(&mut self.staged);
                self.cloud_upload(text(0), text(1), bytes, flag(2), flag(3), text(4), text(5));
            }
            "localSave" => {
                let bytes = std::mem::take(&mut self.staged);
                let result = self.local.save(&text(0), &text(1), &text(2), &bytes);
                self.push_local();
                match result {
                    Ok(()) => self.js("rbxLocalSaved(true, '')"),
                    Err(error) => self.js(&format!(
                        "rbxLocalSaved(false, {})",
                        quote(&error.to_string())
                    )),
                }
            }
            "localOpen" => self.local_open(text(0), text(1)),
            "localDiscard" => {
                self.local.discard(&text(0));
                self.push_local();
            }
            "git" => self.git(&text(0), text(1)),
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
                self.cloud_place = None;
                self.set_project(project::of_place(path));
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
        self.remember_entry(json!({ "id": id, "name": name, "size": size }));
    }

    /// Puts a place from the account first in the recent list: tapping it
    /// downloads it again (or offers its local copy).
    fn remember_place(&mut self, universe: &str, place: &str, name: &str, size: usize) {
        self.remember_entry(json!({
            "id": format!("roblox:{universe}:{place}"),
            "name": name,
            "size": size,
            "universe": universe,
            "place": place,
        }));
    }

    fn remember_entry(&mut self, mut entry: Value) {
        let id = entry["id"].as_str().unwrap_or_default().to_string();
        self.recents
            .retain(|recent| recent["id"].as_str() != Some(id.as_str()));
        entry["time"] = json!(SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis() as u64)
            .unwrap_or(0));
        self.recents.insert(0, entry);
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

// ---- Roblox accounts, GitHub projects --------------------------------------

impl Host {
    fn push_cloud(&self) {
        self.js(&format!(
            "window.__rbxCloud = {}; window.rbxCloudChanged && rbxCloudChanged()",
            quote(&self.cloud.state_json())
        ));
    }

    fn push_local(&self) {
        self.js(&format!(
            "window.__rbxLocal = {}; window.rbxLocalChanged && rbxLocalChanged()",
            quote(&self.local.json())
        ));
    }

    fn push_scm(&self) {
        self.js(&format!(
            "window.__rbxGit = {}; window.rbxGitChanged && rbxGitChanged()",
            quote(&self.scm.json())
        ));
    }

    /// A line for the page's Output panel.
    fn git_log(&self, line: &str) {
        self.js(&format!("window.rbxGitLog && rbxGitLog({})", quote(line)));
    }

    /// Runs `work` on its own thread, then `done` with its result here.
    fn spawn<T: Send + 'static>(
        &self,
        work: impl FnOnce() -> T + Send + 'static,
        done: impl FnOnce(&mut Host, T) + Send + 'static,
    ) {
        let proxy = self.proxy.clone();
        std::thread::spawn(move || {
            let result = work();
            let _ = proxy.send_event(UserEvent::Run(Box::new(move |host: &mut Host| {
                done(host, result)
            })));
        });
    }

    /// Sends log lines from any thread to the page.
    fn logger(&self) -> tools::Log {
        let proxy = Mutex::new(self.proxy.clone());
        Arc::new(move |line: String| {
            if let Ok(proxy) = proxy.lock() {
                let _ = proxy.send_event(UserEvent::Run(Box::new(move |host: &mut Host| {
                    host.git_log(&line)
                })));
            }
        })
    }

    /// A Roblox step with the account screen's busy flag and error banner.
    fn cloud_task<T: Send + 'static>(
        &mut self,
        work: impl FnOnce() -> roblox::Result<T> + Send + 'static,
        apply: impl FnOnce(&mut Host, T) + Send + 'static,
    ) {
        if self.cloud.busy {
            return;
        }
        self.cloud.busy = true;
        self.cloud.error.clear();
        self.push_cloud();
        self.spawn(work, move |host, result| {
            host.cloud.busy = false;
            match result {
                Ok(value) => apply(host, value),
                Err(error) => host.cloud.error = error.message,
            }
            host.push_cloud();
        });
    }

    fn cloud_connect(&mut self, kind: &'static str, secret: String) {
        if secret.is_empty() {
            return;
        }
        let stored = secret.clone();
        self.cloud_task(
            move || {
                if kind == cloud::KIND_COOKIE {
                    cloud::summarize_cookie(&secret, &[])
                } else {
                    cloud::summarize_key(&secret, &[])
                }
            },
            move |host, summary| host.cloud.accounts.add(kind, &stored, summary),
        );
    }

    /// Re-reads the active account; with `place`, adds that place's game
    /// first.
    fn cloud_refresh(&mut self, place: Option<String>) {
        let Some(mut account) = self.cloud.accounts.active().cloned() else {
            return;
        };
        let id = account.id.clone();
        self.cloud_task(
            move || {
                let mut added = None;
                if let Some(place) = place {
                    let universe = roblox::Roblox::new(&account.secret, account.is_cookie())
                        .universe_of(&place)?;
                    if !account.extra.contains(&universe) {
                        account.extra.push(universe.clone());
                    }
                    added = Some(universe);
                }
                let mut summary = cloud::summarize(&account)?;
                cloud::keep_loaded_groups(&account.summary, &mut summary);
                Ok((summary, added))
            },
            move |host, (summary, added): (Value, Option<String>)| {
                if let Some(account) = host.cloud.accounts.find_mut(&id) {
                    account.summary = summary;
                    if let Some(universe) = added {
                        if !account.extra.contains(&universe) {
                            account.extra.push(universe);
                        }
                    }
                }
                host.cloud.accounts.save();
            },
        );
    }

    fn cloud_group(&mut self, group: String) {
        let Some(account) = self
            .cloud
            .accounts
            .active()
            .filter(|a| a.is_cookie())
            .cloned()
        else {
            return;
        };
        let id = account.id.clone();
        let wanted = group.clone();
        self.cloud_task(
            move || cloud::group_universes(&account.secret, &group),
            move |host, list| {
                if let Some(account) = host.cloud.accounts.find_mut(&id) {
                    if let Some(groups) = account
                        .summary
                        .get_mut("groups")
                        .and_then(Value::as_array_mut)
                    {
                        for entry in groups {
                            if entry.get("id").and_then(Value::as_str) == Some(wanted.as_str()) {
                                entry["loaded"] = json!(true);
                                entry["universes"] = Value::Array(list.clone());
                            }
                        }
                    }
                }
                host.cloud.accounts.save();
            },
        );
    }

    fn cloud_attach_key(&mut self, key: String) {
        let Some(account) = self
            .cloud
            .accounts
            .active()
            .filter(|a| a.is_cookie())
            .cloned()
        else {
            return;
        };
        let id = account.id.clone();
        let stored = key.clone();
        self.cloud_task(
            move || cloud::check_attached_key(&account, &key),
            move |host, info| {
                if let Some(account) = host.cloud.accounts.find_mut(&id) {
                    account.key = stored;
                    account.key_info = info;
                }
                host.cloud.accounts.save();
            },
        );
    }

    /// roblox.com's sign-in page in a window of its own (InPrivate: nothing
    /// stays in it); the session is taken as soon as Roblox sets it.
    fn open_login(&mut self, target: &EventLoopWindowTarget<UserEvent>) {
        if let Some(login) = &self.login {
            login.window.set_focus();
            return;
        }
        let failed = |host: &mut Host, error: String| {
            host.cloud.error = format!(
                "{}: {error}",
                host.tr("Не удалось открыть вход", "Couldn't open the sign-in")
            );
            host.push_cloud();
        };
        let window = match WindowBuilder::new()
            .with_title(self.tr(
                "Вход в Roblox — RobloxExplorer",
                "Sign in to Roblox — RobloxExplorer",
            ))
            .with_inner_size(LogicalSize::new(520.0, 760.0))
            .with_window_icon(window_icon())
            .build(target)
        {
            Ok(window) => window,
            Err(error) => return failed(self, error.to_string()),
        };
        let mut context = WebContext::new(local_data_dir().map(|dir| dir.join("WebView2-login")));
        let proxy = self.proxy.clone();
        let webview = WebViewBuilder::new_with_web_context(&mut context)
            .with_url("https://www.roblox.com/login")
            .with_incognito(true)
            .with_on_page_load_handler(move |event, _url| {
                if matches!(event, PageLoadEvent::Finished) {
                    let _ = proxy.send_event(UserEvent::LoginLoaded);
                }
            })
            .build(&window);
        match webview {
            Ok(webview) => {
                self.login = Some(Login {
                    window,
                    webview,
                    _context: context,
                });
            }
            Err(error) => failed(self, error.to_string()),
        }
    }

    fn login_check(&mut self) {
        let Some(login) = &self.login else {
            return;
        };
        let cookies = login
            .webview
            .cookies_for_url("https://www.roblox.com")
            .unwrap_or_default();
        let Some(session) = cookies
            .iter()
            .find(|c| c.name() == ".ROBLOSECURITY" && c.value().len() > 50)
            .map(|c| c.value().to_string())
        else {
            return;
        };
        // The app keeps the session (sealed); the sign-in window shouldn't.
        let _ = login.webview.clear_all_browsing_data();
        self.login = None;
        self.window.set_focus();
        self.cloud_connect(cloud::KIND_COOKIE, session);
    }

    fn cloud_open(&mut self, universe: String, place: String, name: String) {
        let Some(account) = self.cloud.accounts.active().cloned() else {
            let message = self
                .tr(
                    "Аккаунт Roblox не подключён",
                    "No Roblox account is connected",
                )
                .to_string();
            self.js(&format!("rbxOpenFailed({})", quote(&message)));
            return;
        };
        let wanted = place.clone();
        self.spawn(
            move || roblox::Roblox::new(&account.secret, account.is_cookie()).download(&wanted),
            move |host, result| match result {
                Ok(bytes) => host.opened_place(&universe, &place, &name, bytes, false),
                Err(error) => host.js(&format!("rbxOpenFailed({})", quote(&error.message))),
            },
        );
    }

    /// A place's bytes — downloaded, or its local copy (`local`) — go to
    /// the page, bound to the place so "save" goes back there.
    fn opened_place(
        &mut self,
        universe: &str,
        place: &str,
        name: &str,
        bytes: Vec<u8>,
        local: bool,
    ) {
        let size = bytes.len();
        if let Ok(mut doc) = self.doc.lock() {
            *doc = bytes;
        }
        // Not a file: "save" goes back to Roblox, never over a file.
        self.path = None;
        self.window.set_title(&format!("{name} — {TITLE}"));
        self.set_project(None);
        self.scm.linked = self
            .index_file()
            .and_then(|file| project::for_place(&file, place));
        self.cloud_place = Some((universe.to_string(), place.to_string()));
        self.remember_place(universe, place, name, size);
        self.push_scm();
        self.js(&format!(
            "rbxOpenCloud({}, {}, {}, {local})",
            quote(name),
            quote(universe),
            quote(place)
        ));
    }

    /// Opens `place`'s local copy.
    fn local_open(&mut self, universe: String, place: String) {
        match self.local.read(&place) {
            Ok((meta, bytes)) => {
                let name = meta["name"]
                    .as_str()
                    .filter(|name| !name.is_empty())
                    .map_or_else(|| format!("{place}.rbxl"), str::to_string);
                let universe = meta["universe"]
                    .as_str()
                    .filter(|u| !u.is_empty())
                    .map_or(universe, str::to_string);
                self.opened_place(&universe, &place, &name, bytes, true);
            }
            Err(error) => {
                let message = format!(
                    "{}: {error}",
                    self.tr(
                        "Не удалось открыть локальную копию",
                        "Couldn't open the local copy"
                    )
                );
                self.push_local();
                self.js(&format!("rbxOpenFailed({})", quote(&message)));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn cloud_upload(
        &mut self,
        universe: String,
        place: String,
        bytes: Vec<u8>,
        xml: bool,
        publish: bool,
        title: String,
        notes: String,
    ) {
        let Some(account) = self.cloud.accounts.active().cloned() else {
            let message = self
                .tr(
                    "Аккаунт Roblox не подключён",
                    "No Roblox account is connected",
                )
                .to_string();
            self.js(&format!(
                "rbxCloudUploaded(false, 0, {}, '')",
                quote(&message)
            ));
            return;
        };
        self.spawn(
            move || {
                cloud::upload(
                    &account, &universe, &place, &bytes, xml, publish, &title, &notes,
                )
            },
            |host, (result, notes_error): (roblox::Result<i64>, String)| match result {
                Ok(version) => host.js(&format!(
                    "rbxCloudUploaded(true, {version}, '', {})",
                    quote(&notes_error)
                )),
                Err(error) => host.js(&format!(
                    "rbxCloudUploaded(false, 0, {}, '')",
                    quote(&error.message)
                )),
            },
        );
    }

    // ---- GitHub ---------------------------------------------------------------

    fn index_file(&self) -> Option<PathBuf> {
        self.scm.index.clone()
    }

    /// The open document's project (or none); remembered, and its Git
    /// status fetched in the background.
    fn set_project(&mut self, project: Option<project::Project>) {
        let same = match (&self.scm.project, &project) {
            (Some(a), Some(b)) => a.dir == b.dir,
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.stop_serve();
        }
        self.scm.linked = None;
        self.scm.error.clear();
        if let (Some(project), Some(file)) = (&project, self.index_file()) {
            project::remember(&file, project);
        }
        self.scm.project = project.clone();
        self.push_scm();
        if let Some(project) = project {
            let ctx = self.ctx();
            self.spawn(
                move || scm::refreshed(&ctx, project),
                |host, fresh| {
                    if host
                        .scm
                        .project
                        .as_ref()
                        .is_some_and(|p| p.dir == fresh.dir)
                    {
                        host.scm.project = Some(fresh);
                        host.push_scm();
                    }
                },
            );
        }
    }

    /// Finds out once whether Git Credential Manager is there.
    fn check_tools(&self) {
        let dir = self.tools_dir.clone();
        self.spawn(
            move || tools::find_git(&dir).map(|git| tools::has_gcm(&git)),
            |host, gcm| {
                host.scm.gcm = Some(gcm.unwrap_or(false));
                host.push_scm();
            },
        );
    }

    fn ctx(&self) -> scm::Ctx {
        scm::Ctx {
            tools: tools::Tools {
                dir: self.tools_dir.clone(),
                token: self.scm.github.as_ref().map(|a| a.token.clone()),
                log: self.logger(),
            },
            github: self.scm.github.clone(),
            cancel: self.scm.cancel.clone(),
        }
    }

    /// A GitHub step: `busy` shows meanwhile; a failure lands in the
    /// panel's error line (and the log).
    fn scm_task<T: Send + 'static>(
        &mut self,
        busy: &str,
        work: impl FnOnce(&scm::Ctx) -> Result<T, String> + Send + 'static,
        apply: impl FnOnce(&mut Host, T) + Send + 'static,
    ) {
        if !self.scm.busy.is_empty() {
            return;
        }
        self.scm.busy = busy.to_string();
        self.scm.error.clear();
        self.push_scm();
        self.git_log(busy);
        let ctx = self.ctx();
        self.spawn(
            move || work(&ctx),
            move |host, result| {
                host.scm.busy.clear();
                match result {
                    Ok(value) => apply(host, value),
                    Err(error) => {
                        host.git_log(&error);
                        host.scm.error = error;
                    }
                }
                host.push_scm();
            },
        );
    }

    fn set_github(&mut self, account: Option<github::Account>) {
        if let Some(file) = &self.scm.github_file {
            match &account {
                Some(account) => account.save(file),
                None => vault::clear(file),
            }
        }
        self.scm.github = account;
        self.scm.repos = None;
    }

    /// The page's `gitCall(cmd, arg)`.
    fn git(&mut self, cmd: &str, arg: String) {
        match cmd {
            "signIn" => {
                let busy = self.tr(
                    "Войдите в GitHub в открывшемся окне браузера…",
                    "Sign in to GitHub in the browser window that opened…",
                );
                self.scm_task(busy, scm::sign_in_gcm, |host, account| {
                    let login = account.login.clone();
                    host.set_github(Some(account));
                    host.scm.gcm = Some(true);
                    let line = format!(
                        "{} @{login}",
                        host.tr("GitHub: вошли как", "GitHub: signed in as")
                    );
                    host.git_log(&line);
                });
            }
            "signInToken" => {
                let busy = self.tr("Проверяю токен…", "Checking the token…");
                self.scm_task(
                    busy,
                    move |_| scm::sign_in_token(&arg),
                    |host, account| {
                        host.set_github(Some(account));
                    },
                );
            }
            "signOut" => {
                self.set_github(None);
                self.push_scm();
            }
            "cancel" => {
                if let Ok(mut slot) = self.scm.cancel.lock() {
                    if let Some(child) = slot.as_mut() {
                        let _ = child.kill();
                    }
                }
            }
            "dismiss" => {
                self.scm.error.clear();
                self.push_scm();
            }
            "repos" => {
                let busy = self.tr("Загружаю список репозиториев…", "Loading the repositories…");
                self.scm_task(
                    busy,
                    |ctx| {
                        let token = ctx
                            .github
                            .as_ref()
                            .map(|a| a.token.clone())
                            .unwrap_or_default();
                        github::repos(&token)
                    },
                    |host, list| host.scm.repos = Some(list),
                );
            }
            "pickRoot" => {
                // Starts at what the create form holds, if that exists.
                let start = scm::parse_root(&arg)
                    .ok()
                    .filter(|dir| dir.is_dir())
                    .unwrap_or_else(|| self.scm.root.clone());
                let picked = rfd::FileDialog::new()
                    .set_title(self.tr("Папка для проектов", "The folder for projects"))
                    .set_directory(&start)
                    .pick_folder();
                if let Some(dir) = picked {
                    self.set_root(dir);
                    self.push_scm();
                }
            }
            "create" => self.project_create(&arg),
            "open" => self.project_open(PathBuf::from(arg)),
            "openFolder" => {
                let picked = rfd::FileDialog::new()
                    .set_title(self.tr(
                        "Папка проекта (Rojo или RobloxExplorer)",
                        "The project folder (Rojo or RobloxExplorer)",
                    ))
                    .set_directory(&self.scm.root)
                    .pick_folder();
                if let Some(dir) = picked {
                    self.project_open(dir);
                }
            }
            "clone" => {
                let root = self.scm.root.clone();
                let busy = format!("{} {arg}…", self.tr("Скачиваю", "Cloning"));
                self.scm_task(
                    &busy,
                    move |ctx| scm::clone(ctx, &root, &arg),
                    |host, project| host.open_project_place(project),
                );
            }
            "read" => {
                let Some(project) = self.scm.project.clone() else {
                    return;
                };
                let ctx = self.ctx();
                self.spawn(
                    move || scm::read(&ctx, &project),
                    |host, result| match result {
                        Ok(files) => host.js(&format!(
                            "window.rbxProjectFiles && rbxProjectFiles({})",
                            quote(&files.to_string())
                        )),
                        Err(error) => {
                            host.git_log(&error);
                            host.scm.error = error;
                            host.push_scm();
                        }
                    },
                );
            }
            "sync" => self.project_sync(&arg),
            "commit" => {
                let Some(mut project) = self.scm.project.clone() else {
                    return;
                };
                let busy = self.tr(
                    "Коммит и отправка на GitHub…",
                    "Committing and pushing to GitHub…",
                );
                self.scm_task(
                    busy,
                    move |ctx| scm::commit(ctx, &mut project, &arg).map(|made| (project, made)),
                    |host, (project, made): (project::Project, bool)| {
                        host.scm.project = Some(project);
                        let line = if made {
                            host.tr(
                                "Закоммичено и отправлено на GitHub.",
                                "Committed and pushed to GitHub.",
                            )
                        } else {
                            host.tr(
                                "Нечего коммитить — отправлено то, что было.",
                                "Nothing to commit — pushed what was there.",
                            )
                        };
                        host.git_log(line);
                        host.js(&format!(
                            "window.rbxGitDone && rbxGitDone('commit', {})",
                            quote(line)
                        ));
                    },
                );
            }
            "pull" => {
                let Some(mut project) = self.scm.project.clone() else {
                    return;
                };
                let busy = self.tr("Получаю изменения с GitHub…", "Pulling from GitHub…");
                self.scm_task(
                    busy,
                    move |ctx| scm::pull(ctx, &mut project).map(|_| project),
                    |host, project| host.open_project_place(project),
                );
            }
            "refresh" => {
                if let Some(project) = self.scm.project.clone() {
                    self.set_project(Some(project));
                }
            }
            "serve" => {
                if arg == "off" {
                    self.stop_serve();
                    self.push_scm();
                } else {
                    self.start_serve();
                }
            }
            "wally" => {
                let Some(project) = self.scm.project.clone() else {
                    return;
                };
                let busy = self.tr("wally install…", "wally install…");
                self.scm_task(
                    busy,
                    move |ctx| scm::wally_install(ctx, &project.dir),
                    |host, ()| {
                        let line = host.tr(
                            "Пакеты Wally установлены в Packages/.",
                            "Wally packages installed in Packages/.",
                        );
                        host.git_log(line);
                    },
                );
            }
            "showFolder" => {
                if let Some(project) = &self.scm.project {
                    let _ = proc::command("explorer.exe").arg(&project.dir).spawn();
                }
            }
            "openRepo" => {
                if let Some(project) = &self.scm.project {
                    if !project.repo.is_empty() {
                        open_url(&github::web_url(&project.repo));
                    }
                }
            }
            _ => {}
        }
    }

    /// `create`: the page staged the place's bytes and sent the rest.
    fn project_create(&mut self, arg: &str) {
        let place = std::mem::take(&mut self.staged);
        let options: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
        let text = |key: &str| {
            options
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let flag = |key: &str| options.get(key).and_then(Value::as_bool).unwrap_or(false);
        let files = options
            .get("files")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let project_file = text("project");
        let wally = flag("wally");
        let (universe, place_id) = self.cloud_place.clone().unwrap_or_default();
        if text("mode") == "adopt" {
            let dir = PathBuf::from(text("dir"));
            let busy = self.tr(
                "Записываю версию из Roblox в проект…",
                "Putting the Roblox version into the project…",
            );
            self.scm_task(
                busy,
                move |ctx| {
                    scm::adopt(
                        ctx,
                        &dir,
                        &place,
                        scm::Files {
                            files: &files,
                            project_file: &project_file,
                        },
                        wally,
                    )
                },
                |host, project| host.project_ready(project),
            );
            return;
        }
        let name = text("name");
        let private = flag("private");
        let root = match text("root").trim() {
            "" => self.scm.root.clone(),
            typed => match scm::parse_root(typed) {
                Ok(root) => root,
                Err(error) => {
                    self.git_log(&error);
                    self.scm.error = error;
                    self.push_scm();
                    return;
                }
            },
        };
        let remembered = root.clone();
        let busy = format!("{} {name}…", self.tr("Создаю проект", "Making the project"));
        self.scm_task(
            &busy,
            move |ctx| {
                scm::create(
                    ctx,
                    &root,
                    &name,
                    private,
                    wally,
                    &universe,
                    &place_id,
                    &place,
                    scm::Files {
                        files: &files,
                        project_file: &project_file,
                    },
                )
            },
            move |host, project| {
                // The folder the project went to is the default from now on.
                host.set_root(remembered);
                host.project_ready(project)
            },
        );
    }

    /// The folder new projects and clones go to; remembered.
    fn set_root(&mut self, dir: PathBuf) {
        if dir == self.scm.root {
            return;
        }
        if let Some(config) = &self.config {
            let _ = std::fs::create_dir_all(config);
            let _ = std::fs::write(config.join("projects-root.txt"), dir.display().to_string());
        }
        self.scm.root = dir;
    }

    /// The open document now lives in `project`'s place file.
    fn project_ready(&mut self, project: project::Project) {
        let path = project.place_path();
        let name = file_name(&path);
        let size = std::fs::metadata(&path)
            .map(|m| m.len() as usize)
            .unwrap_or(0);
        self.path = Some(path.clone());
        self.window.set_title(&format!("{name} — {TITLE}"));
        self.remember(&path, &name, size);
        self.set_project(Some(project));
        self.js(&format!(
            "window.rbxProjectCreated && rbxProjectCreated({})",
            quote(&name)
        ));
    }

    fn project_open(&mut self, dir: PathBuf) {
        let busy = self.tr("Открываю проект…", "Opening the project…");
        self.scm_task(
            busy,
            move |ctx| scm::open_dir(ctx, &dir),
            |host, project| host.open_project_place(project),
        );
    }

    fn open_project_place(&mut self, project: project::Project) {
        let path = project.place_path();
        self.open_path(&path);
    }

    /// `sync`: the scripts (and Rojo file) to write; maybe a commit.
    fn project_sync(&mut self, arg: &str) {
        let Some(mut project) = self.scm.project.clone() else {
            return;
        };
        let options: Value = serde_json::from_str(arg).unwrap_or(Value::Null);
        let files = options
            .get("files")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let project_file = options
            .get("project")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let wally = options
            .get("wally")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let commit = options
            .get("commit")
            .and_then(Value::as_str)
            .filter(|m| !m.is_empty())
            .map(str::to_string);
        let busy = if commit.is_some() {
            self.tr(
                "Записываю скрипты, коммит и отправка…",
                "Writing scripts, committing and pushing…",
            )
        } else {
            self.tr(
                "Записываю скрипты в папку проекта…",
                "Writing scripts to the project folder…",
            )
        };
        self.scm_task(
            busy,
            move |ctx| {
                let line = scm::sync(
                    ctx,
                    &mut project,
                    scm::Files {
                        files: &files,
                        project_file: &project_file,
                    },
                    wally,
                    commit.as_deref(),
                )?;
                Ok((project, line))
            },
            |host, (project, line): (project::Project, String)| {
                host.scm.project = Some(project);
                host.git_log(&line);
                host.js(&format!(
                    "window.rbxGitDone && rbxGitDone('sync', {})",
                    quote(&line)
                ));
            },
        );
    }

    fn start_serve(&mut self) {
        let Some(project) = self.scm.project.clone() else {
            return;
        };
        if self.scm.serve.is_some() {
            return;
        }
        let port = self.scm.port;
        let busy = self.tr("Запускаю rojo serve…", "Starting rojo serve…");
        self.scm_task(
            busy,
            move |ctx| scm::serve(ctx, &project.dir, port),
            move |host, mut cmd| match cmd
                .stdout(Stdio::piped())
                .stderr(Stdio::piped())
                .stdin(Stdio::null())
                .spawn()
            {
                Ok(mut child) => {
                    let log = host.logger();
                    for stream in [
                        child
                            .stdout
                            .take()
                            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
                        child
                            .stderr
                            .take()
                            .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        let log = log.clone();
                        std::thread::spawn(move || {
                            for line in std::io::BufReader::new(stream)
                                .lines()
                                .map_while(Result::ok)
                            {
                                if !line.trim().is_empty() {
                                    log(format!("rojo: {line}"));
                                }
                            }
                        });
                    }
                    host.scm.serve = Some(child);
                    let line = format!(
                        "{} localhost:{port}",
                        host.tr(
                            "Rojo запущен — подключитесь плагином Rojo в Studio:",
                            "Rojo is running — connect with the Rojo plugin in Studio:"
                        )
                    );
                    host.git_log(&line);
                }
                Err(error) => host.scm.error = format!("rojo serve: {error}"),
            },
        );
    }

    fn stop_serve(&mut self) {
        if let Some(mut child) = self.scm.serve.take() {
            let _ = child.kill();
            let _ = child.wait();
            let line = self.tr("Rojo остановлен.", "Rojo stopped.");
            self.git_log(line);
        }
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
