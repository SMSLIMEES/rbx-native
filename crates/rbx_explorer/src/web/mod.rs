//! The page side: the app's state, the screens' DOM, and the events that
//! drive them. One delegated listener per event type reads `data-act` off
//! whatever was tapped; the HTML itself comes from [`crate::ui`].
//!
//! The host page (`web/index.html`) supplies `window.rbxHost`, the few
//! things only it can do: open the platform's file picker, save bytes
//! (Android's Storage Access Framework, or a browser download), remember
//! recent files, tint the system bars. It calls back into the exported
//! `rbx_*` functions below.

mod cloudsave;
mod desk;
mod dom;
mod editing;
mod editor;
mod git;
mod localsave;
mod luau;
mod picker;

use std::cell::RefCell;
use std::collections::HashMap;

use rbx_dom::Ref;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{Element, Event, KeyboardEvent, MouseEvent};

use crate::cloud::{place_file_name, place_id_from, CloudState, CloudTarget, CloudView, Section};
use crate::complete::{api::Api, complete_with, Completion, World};
use crate::document::{script_kind, Document, Format, ScriptKind};
use crate::explorer::{all_scripts, path_names, Explorer};
use crate::history::History;
use crate::i18n::Lang;
use crate::icons::symbols as s;
use crate::props::plural;
use crate::ui::{self, row_height, Recent, Tab};
use editor::Editor;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = rbxHost)]
    fn pick();
    #[wasm_bindgen(js_namespace = rbxHost)]
    fn save(name: &str, bytes: &[u8], overwrite: bool);
    #[wasm_bindgen(js_namespace = rbxHost)]
    fn recents() -> String;
    #[wasm_bindgen(js_namespace = rbxHost, js_name = openRecent)]
    fn open_recent(id: &str);
    #[wasm_bindgen(js_namespace = rbxHost, js_name = setBars)]
    fn set_bars(dark: bool);
    /// Tells the host app the interface language (`ru`/`en`) for its own
    /// dialogs and messages.
    #[wasm_bindgen(js_namespace = rbxHost, js_name = setLang)]
    fn host_set_lang(code: &str);
    /// Whether the page runs inside a host app (Android, Windows).
    #[wasm_bindgen(js_namespace = rbxHost, js_name = isApp)]
    fn host_is_app() -> bool;
    #[wasm_bindgen(js_namespace = rbxHost)]
    fn copy(text: &str);
    #[wasm_bindgen(js_namespace = rbxHost)]
    fn exit();
    #[wasm_bindgen(js_namespace = rbxHost, js_name = openUrl)]
    fn open_url(url: &str);

    // The Roblox account (see `crate::cloud`). The host answers each of
    // these later, through `rbx_cloud_changed`, `rbx_open_cloud` /
    // `rbx_open_failed` and `rbx_cloud_uploaded`.
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudState)]
    fn cloud_state() -> String;
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudConnect)]
    fn cloud_connect(key: &str);
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudDisconnect)]
    fn cloud_disconnect();
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudRefresh)]
    fn cloud_refresh();
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudAddPlace)]
    fn cloud_add_place(place: &str);
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudOpen)]
    fn cloud_open(universe: &str, place: &str, name: &str);
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudUpload)]
    fn cloud_upload(
        universe: &str,
        place: &str,
        bytes: &[u8],
        xml: bool,
        publish: bool,
        title: &str,
        notes: &str,
    );
    /// Signs in on roblox.com, in the host's own browser window.
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudLogin)]
    fn cloud_login();
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudConnectCookie)]
    fn cloud_connect_cookie(cookie: &str);
    /// Makes account `id` the active one.
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudSwitch)]
    fn cloud_switch(id: &str);
    /// Gives the active sign-in an API key of its own (saving without
    /// publishing), or takes it away.
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudAttachKey)]
    fn cloud_attach_key(key: &str);
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudDetachKey)]
    fn cloud_detach_key();
    /// Fetches the games of group `id` (cookie accounts).
    #[wasm_bindgen(js_namespace = rbxHost, js_name = cloudGroup)]
    fn cloud_group(id: &str);
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Screen {
    Home,
    Cloud,
    Loading,
    Doc,
    Editor,
    Settings,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Overlay {
    None,
    Sheet,
    Menu,
    Dialog,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Theme {
    System,
    Light,
    Dark,
}

/// What to do once a save the user asked for finishes.
#[derive(Clone, Copy, PartialEq, Eq)]
enum AfterSave {
    Nothing,
    Close,
}

struct App {
    screen: Screen,
    overlay: Overlay,
    document: Option<Document>,
    /// Whether the host can write the file back where it came from.
    writable: bool,
    explorer: Explorer,
    scripts: Vec<Ref>,
    tab: Tab,
    script_query: String,
    edited_only: bool,
    selected: Option<Ref>,
    drawn_rows: (usize, usize),
    tree_scroll: i32,
    list_scroll: i32,
    editor: Option<Editor>,
    histories: HashMap<Ref, History>,
    font_size: f64,
    theme: Theme,
    save_as_format: Format,
    pending_save: Option<(String, Format, usize, AfterSave)>,
    snack_timer: Option<i32>,
    /// The host's Roblox account summary, re-read on every change.
    cloud: CloudState,
    /// Where an open document lives on Roblox, if it came from there.
    cloud_target: Option<CloudTarget>,
    /// The account screen's section, open group, and whether an account
    /// is being added.
    cloud_view: CloudView,
    /// How many accounts there were when adding one began.
    accounts_before: usize,
    /// A place being downloaded: where it goes once it arrives.
    cloud_loading: Option<CloudTarget>,
    /// An upload in flight.
    pending_cloud: Option<cloudsave::Upload>,
    /// "Save as" / "publish as" in progress: picking the place.
    pick: Option<cloudsave::Pick>,
    /// A key being added to the sign-in: say how it went once the host is done.
    key_wait: bool,
    /// The autocomplete strip, while it shows: the suggestions, the caret
    /// they are for, and the chip Tab takes.
    completion: Option<(Completion, usize, usize)>,
    /// Whether to suggest at all (the editor menu turns it off).
    complete_on: bool,
    /// The language the open document's scripts are read as: highlighting,
    /// autocomplete, and which checker looks at them (see
    /// [`App::set_dialect`]).
    dialect: crate::highlight::Dialect,
    /// Objects copied or cut (kept across files).
    clipboard: Option<crate::edit::Clipboard>,
    /// The object whose sheet is open (or under the open dialog).
    sheet_ref: Option<Ref>,
    /// What the open value dialog edits.
    edit_target: Option<editing::EditTarget>,
    /// The kind picked in the new-attribute dialog.
    attr_kind: usize,
    /// Where the insert dialog puts the new object.
    insert_parent: Option<Ref>,
    /// The object the "move to" dialog moves.
    move_ref: Option<Ref>,
    /// The tree row being dragged (desktop drag and drop).
    drag_ref: Option<Ref>,
    /// Custom interface and editor colours.
    look: crate::settings::Look,
    /// The screen the settings were opened from.
    settings_from: Screen,
    /// The desktop layout (see `desk`): three panes instead of screens.
    desktop: bool,
    /// The scripts open in tabs (desktop), in order.
    tabs: Vec<Ref>,
    /// Caret and scroll of the scripts in tabs that are not shown.
    views: HashMap<Ref, editor::View>,
    /// The tree row whose name is being edited in place.
    renaming: Option<Ref>,
    /// The object the Properties panel shows.
    props_ref: Option<Ref>,
    /// The mouse gesture under way (desktop).
    gesture: desk::Gesture,
    /// A drag just ended: the click that follows is swallowed.
    just_dragged: bool,
    /// The program's style (settings).
    style: crate::settings::Style,
    /// Type checking and formatting (see `luau`).
    luau: luau::Luau,
    /// The panel under the code on a computer, if open.
    bottom: Option<crate::desk_ui::Bottom>,
    /// The square colour picker, while open.
    picker: Option<picker::Picker>,
    /// Whether the suggestion strip may be scrolled off its first chip.
    suggest_scrolled: bool,
    /// GitHub projects (the Windows app).
    git: git::GitView,
    /// Local copies of Roblox places.
    local: localsave::LocalView,
}

thread_local! {
    static APP: RefCell<Option<App>> = const { RefCell::new(None) };
}

/// Runs `f` on the app, unless it is already busy (an event fired from
/// inside another handler is dropped rather than panicking).
fn with_app<R>(f: impl FnOnce(&mut App) -> R) -> Option<R> {
    APP.with(|cell| {
        let mut guard = cell.try_borrow_mut().ok()?;
        guard.as_mut().map(f)
    })
}

#[wasm_bindgen(start)]
pub fn start() {
    console_error_panic_hook::set_once();
    let theme = match dom::storage_get("theme").as_deref() {
        Some("light") => Theme::Light,
        Some("dark") => Theme::Dark,
        _ => Theme::System,
    };
    let font_size = dom::storage_get("code-size")
        .and_then(|size| size.parse::<f64>().ok())
        .filter(|size| (9.0..=24.0).contains(size))
        .unwrap_or(13.0);
    let app = App {
        screen: Screen::Home,
        overlay: Overlay::None,
        document: None,
        writable: false,
        explorer: Explorer::default(),
        scripts: Vec::new(),
        tab: Tab::Tree,
        script_query: String::new(),
        edited_only: false,
        selected: None,
        drawn_rows: (usize::MAX, 0),
        tree_scroll: 0,
        list_scroll: 0,
        editor: None,
        histories: HashMap::new(),
        font_size,
        theme,
        save_as_format: Format::Binary,
        pending_save: None,
        snack_timer: None,
        cloud: CloudState::default(),
        cloud_target: None,
        cloud_view: CloudView::default(),
        accounts_before: 0,
        cloud_loading: None,
        pending_cloud: None,
        pick: None,
        key_wait: false,
        completion: None,
        complete_on: dom::storage_get("complete").as_deref() != Some("off"),
        dialect: crate::highlight::Dialect::Luau,
        clipboard: None,
        sheet_ref: None,
        edit_target: None,
        attr_kind: 0,
        insert_parent: None,
        move_ref: None,
        drag_ref: None,
        look: crate::settings::Look::parse(&dom::storage_get("look").unwrap_or_default()),
        settings_from: Screen::Home,
        desktop: desk::wants_desktop(),
        tabs: Vec::new(),
        views: HashMap::new(),
        renaming: None,
        props_ref: None,
        gesture: desk::Gesture::None,
        just_dragged: false,
        style: crate::settings::Style::from_key(&dom::storage_get("style").unwrap_or_default()),
        luau: luau::Luau::new(),
        picker: None,
        suggest_scrolled: false,
        bottom: crate::desk_ui::Bottom::from_key(
            &dom::storage_get("bottom").unwrap_or_else(|| "problems".to_string()),
        ),
        git: git::GitView::default(),
        local: localsave::LocalView::default(),
    };
    ui::set_desktop(app.desktop);
    // The language: the one picked in settings, else the page's guess from
    // the system (index.html sets `<html lang>` before the module loads).
    let lang = dom::storage_get("lang")
        .and_then(|code| Lang::from_code(&code))
        .or_else(|| {
            dom::document()
                .document_element()
                .and_then(|root| root.get_attribute("lang"))
                .and_then(|code| Lang::from_code(&code))
        })
        .unwrap_or(Lang::Ru);
    crate::i18n::set_lang(lang);
    host_set_lang(lang.code());
    APP.with(|cell| *cell.borrow_mut() = Some(app));
    install_listeners();
    with_app(|app| {
        app.git_init();
        app.apply_theme();
        app.apply_style();
        app.render();
    });
}

// ---- calls from the host page -------------------------------------------

/// The host is reading a file: show the spinner.
#[wasm_bindgen]
pub fn rbx_loading(name: String) {
    with_app(|app| {
        app.close_overlay();
        app.screen = Screen::Loading;
        app.set_screen(&ui::loading(&name));
    });
}

/// The first and last line (1-based) of the editor's selection, or the
/// caret's line twice.
fn editor_selection_lines(editor: &mut Editor) -> (usize, usize) {
    editor.sync_selection();
    let (start, end) = editor.selection();
    let last = if end > start && editor.text[..end].ends_with('\n') {
        end - 1
    } else {
        end
    };
    (editor.line_at(start), editor.line_at(last.max(start)))
}

/// A file arrived. `writable`: whether a plain "save" can write it back.
#[wasm_bindgen]
pub fn rbx_open(name: String, bytes: Vec<u8>, writable: bool) {
    with_app(|app| app.open(&name, &bytes, writable));
}

/// A place downloaded from Roblox arrived: open it, bound to its place so
/// "save" goes back there.
#[wasm_bindgen]
/// `local`: it is the place's local copy, which Roblox doesn't have yet.
pub fn rbx_open_cloud(
    name: String,
    bytes: Vec<u8>,
    universe: String,
    place: String,
    local: Option<bool>,
) {
    with_app(|app| {
        app.cloud_loading = None;
        if app.open(&name, &bytes, false) {
            let publish_only = !app.cloud.can_save(&universe);
            app.cloud_target = Some(CloudTarget {
                universe,
                place,
                name,
                publish_only,
            });
            if local == Some(true) {
                app.local_opened();
            }
        }
    });
}

/// Reading a file (or downloading a place) failed before it reached us.
#[wasm_bindgen]
pub fn rbx_open_failed(message: String) {
    with_app(|app| {
        let loading = app.cloud_loading.take();
        let from_cloud = loading.is_some();
        if app.screen == Screen::Loading {
            app.screen = if app.document.is_some() {
                Screen::Doc
            } else if from_cloud {
                Screen::Cloud
            } else {
                Screen::Home
            };
            app.render();
        }
        let offered = loading.as_ref().is_some_and(|target| {
            app.local_offer_after_failure(&target.place, &target.universe, &message)
        });
        if offered {
            // The local copy is offered instead.
        } else if from_cloud {
            app.show_dialog(&ui::dialog(
                Some(s::CLOUD_OFF),
                tr!("Не удалось скачать плейс", "Couldn't download the place"),
                &ui::esc(&message),
                &[("dismiss", tr!("Понятно", "OK"), "text")],
            ));
        } else {
            app.snack(&trf!(
                "Не удалось открыть файл: {message}",
                "Couldn't open the file: {message}"
            ));
        }
    });
}

/// The Roblox account changed (connected, refreshed, failed, busy).
#[wasm_bindgen]
pub fn rbx_cloud_changed() {
    with_app(|app| {
        app.cloud = CloudState::parse(&cloud_state());
        if matches!(app.screen, Screen::Home | Screen::Cloud) && app.overlay != Overlay::Dialog {
            app.render();
        }
        app.cloud_changed_saves();
    });
}

/// An upload to Roblox finished. `version`: the place's new version number;
/// `notes_error`: why the version's name and notes didn't stick (the
/// upload itself did), empty when they did or there were none.
#[wasm_bindgen]
pub fn rbx_cloud_uploaded(ok: bool, version: f64, message: String, notes_error: Option<String>) {
    with_app(|app| app.cloud_uploaded(ok, version, &message, notes_error.as_deref().unwrap_or("")));
}

/// A save finished. `name` is the file's name now (a "save as" may rename);
/// `writable`: whether the document now lives in a file a plain "save" can
/// write back to (true on Android once it has been written anywhere, false
/// for a browser download).
#[wasm_bindgen]
pub fn rbx_saved(ok: bool, name: String, message: String, writable: bool) {
    with_app(|app| app.saved(ok, &name, &message, writable));
}

/// The system back gesture. Returns whether the app handled it (`false`
/// lets the host close the app).
#[wasm_bindgen]
pub fn rbx_back() -> bool {
    with_app(|app| app.back()).unwrap_or(true)
}

/// The host's recent-file list changed.
#[wasm_bindgen]
pub fn rbx_recents_changed() {
    with_app(|app| {
        if app.screen == Screen::Home {
            app.render();
        }
    });
}

// ---- events --------------------------------------------------------------

fn listen(
    target: &web_sys::EventTarget,
    kind: &str,
    capture: bool,
    f: impl FnMut(Event) + 'static,
) {
    let closure = Closure::<dyn FnMut(Event)>::new(f);
    let _ = target.add_event_listener_with_callback_and_bool(
        kind,
        closure.as_ref().unchecked_ref(),
        capture,
    );
    closure.forget();
}

fn act_target(event: &Event) -> Option<Element> {
    let target = event.target()?.dyn_into::<Element>().ok()?;
    target.closest("[data-act]").ok().flatten()
}

fn target_id(event: &Event) -> String {
    event
        .target()
        .and_then(|target| target.dyn_into::<Element>().ok())
        .map(|element| element.id())
        .unwrap_or_default()
}

fn install_listeners() {
    let document: web_sys::EventTarget = dom::document().into();
    let window: web_sys::EventTarget = dom::window().into();

    listen(&document, "click", false, |event| {
        if let Some(element) = act_target(&event) {
            let act = element.get_attribute("data-act").unwrap_or_default();
            with_app(|app| app.act(&act, &element));
        }
    });

    // Keys and the undo/redo buttons must not take focus off the code, or
    // every press would drop the soft keyboard.
    listen(&document, "mousedown", false, |event| {
        if let Some(element) = act_target(&event) {
            let act = element.get_attribute("data-act").unwrap_or_default();
            if matches!(act.as_str(), "key" | "undo" | "redo" | "complete") {
                event.prevent_default();
            }
        }
        let (Some(mouse), Some(target)) = (
            event.dyn_ref::<MouseEvent>(),
            event.target().and_then(|t| t.dyn_into::<Element>().ok()),
        ) else {
            return;
        };
        with_app(|app| app.on_mouse_down(mouse, &target));
    });

    listen(&document, "input", false, |event| {
        let id = target_id(&event);
        with_app(|app| app.on_input(&id));
    });

    // The app went to the background or came back: no type checks for a
    // page nobody sees.
    listen(&document, "visibilitychange", false, |_| {
        let hidden = dom::document().hidden();
        with_app(|app| app.luau_visibility(hidden));
    });

    // The colour picker's square and hue bar: pointer events, for a
    // finger and a mouse alike.
    listen(&document, "pointerdown", false, |event| {
        if let Some(pointer) = event.dyn_ref::<MouseEvent>() {
            with_app(|app| app.picker_pointer_down(pointer));
        }
    });
    listen(&document, "pointermove", false, |event| {
        if let Some(pointer) = event.dyn_ref::<MouseEvent>() {
            with_app(|app| app.picker_pointer_move(pointer));
        }
    });
    for name in ["pointerup", "pointercancel"] {
        listen(&document, name, false, |_| {
            with_app(|app| app.picker_pointer_up());
        });
    }

    listen(&document, "beforeinput", false, |event| {
        if target_id(&event) != "ta" {
            return;
        }
        let Some(input) = event.dyn_ref::<web_sys::InputEvent>() else {
            return;
        };
        let kind = input.input_type();
        let handled = with_app(|app| {
            let editor = app.editor.as_mut()?;
            match kind.as_str() {
                "insertLineBreak" | "insertParagraph" => editor.newline(),
                "historyUndo" => {
                    editor.undo();
                }
                "historyRedo" => {
                    editor.redo();
                }
                _ => return None,
            }
            app.after_edit();
            Some(())
        })
        .flatten();
        if handled.is_some() {
            event.prevent_default();
        }
    });

    listen(&document, "keydown", false, |event| {
        let Some(key) = event.dyn_ref::<KeyboardEvent>() else {
            return;
        };
        let id = target_id(&event);
        let handled = with_app(|app| app.on_key(key, &id)).unwrap_or(false);
        if handled {
            event.prevent_default();
        }
    });

    // The desktop layout's mouse: dragging a tree row onto another moves
    // it there; dragging a pane's edge resizes it. Plain mouse events
    // rather than HTML drag and drop, which the Windows app's file drop
    // would swallow.
    listen(&document, "mousemove", false, |event| {
        if let Some(mouse) = event.dyn_ref::<MouseEvent>() {
            with_app(|app| {
                app.on_mouse_move(mouse);
                app.editor_hover(mouse);
            });
        }
    });
    listen(&document, "mouseup", false, |event| {
        if let Some(mouse) = event.dyn_ref::<MouseEvent>() {
            with_app(|app| app.on_mouse_up(mouse));
        }
    });
    listen(&document, "click", true, |event| {
        if with_app(|app| std::mem::take(&mut app.just_dragged)).unwrap_or(false) {
            event.stop_propagation();
            event.prevent_default();
        }
    });
    listen(&document, "dblclick", false, |event| {
        let Some(target) = event.target().and_then(|t| t.dyn_into::<Element>().ok()) else {
            return;
        };
        with_app(|app| {
            if app.desktop && app.screen == Screen::Doc {
                app.on_double_click(&target);
            }
        });
    });
    // The middle button closes a tab, as in a browser.
    listen(&document, "auxclick", false, |event| {
        let Some(mouse) = event.dyn_ref::<MouseEvent>() else {
            return;
        };
        if mouse.button() != 1 {
            return;
        }
        let tab = event
            .target()
            .and_then(|t| t.dyn_into::<Element>().ok())
            .and_then(|t| t.closest(".dtab[data-ref]").ok().flatten())
            .and_then(|tab| tab.get_attribute("data-ref"))
            .and_then(|value| value.parse::<u32>().ok());
        if let Some(referent) = tab {
            event.prevent_default();
            with_app(|app| app.close_tab(Ref::new(referent)));
        }
    });
    // Leaving the rename field keeps what was typed.
    listen(&document, "focusout", false, |event| {
        if target_id(&event) == "rn" {
            with_app(App::commit_rename);
        }
    });

    listen(&document, "scroll", true, |event| {
        let id = target_id(&event);
        with_app(|app| app.on_scroll(&id));
    });

    listen(&document, "selectionchange", false, |_| {
        with_app(|app| {
            if let Some(editor) = app.editor.as_mut() {
                let focused = dom::document()
                    .active_element()
                    .is_some_and(|element| element.id() == "ta");
                if focused {
                    editor.sync_selection();
                }
            }
            // The caret went elsewhere (a tap, an arrow key): the
            // suggestions are for a place it has left.
            let caret = app.editor.as_ref().and_then(Editor::caret);
            if app
                .completion
                .as_ref()
                .is_some_and(|(_, at, _)| Some(*at) != caret)
            {
                app.hide_completion();
            }
            if app.editor.is_some() {
                app.refresh_tip();
                app.draw_caret_status();
            }
        });
    });

    listen(&window, "resize", false, |_| {
        with_app(|app| {
            if app.update_layout() {
                return;
            }
            app.drawn_rows = (usize::MAX, 0);
            app.draw_tree();
            if let Some(editor) = app.editor.as_mut() {
                editor.view_moved();
                editor.draw(true);
                editor.reveal_caret();
            }
        });
    });

    if let Ok(Some(query)) = dom::window().match_media("(prefers-color-scheme: dark)") {
        listen(&query.into(), "change", false, |_| {
            with_app(|app| app.apply_theme());
        });
    }
}

// ---- the app ---------------------------------------------------------------

impl App {
    fn set_screen(&self, html: &str) {
        dom::set_html("app", html);
    }

    fn render(&mut self) {
        match self.screen {
            Screen::Home => {
                self.cloud = CloudState::parse(&cloud_state());
                let mut extra = if self.local_available() {
                    self.local_home_section()
                } else {
                    String::new()
                };
                // Places with a local copy show in that card, not twice.
                let recents: Vec<Recent> = parse_recents(&recents())
                    .into_iter()
                    .filter(|recent| !self.local_hides_recent(&recent.id))
                    .collect();
                if self.git_available() {
                    extra.push_str(&crate::git::home_card(&self.git.state));
                }
                self.set_screen(&ui::home(&recents, self.theme_icon(), &self.cloud, &extra));
            }
            Screen::Cloud => {
                self.cloud = CloudState::parse(&cloud_state());
                // A re-render (busy, failed) keeps the key typed so far.
                let typed: Vec<(&str, Option<String>)> = ["cloud-key", "cloud-cookie"]
                    .into_iter()
                    .map(|id| (id, dom::input(id).map(|input| input.value())))
                    .collect();
                if self.cloud_view.adding && self.cloud.accounts.len() > self.accounts_before {
                    // The new account signed in: show its places.
                    self.cloud_view = CloudView::default();
                }
                if !self.cloud.connected {
                    self.cloud_view.adding = false;
                }
                self.set_screen(&ui::cloud_screen(&self.cloud, &self.cloud_view));
                if self.local_available() {
                    self.local_refresh();
                    self.mark_local_rows();
                }
                // Four tabs overflow a phone: keep the selected one in view.
                if let Some(chip) = dom::by_id("app")
                    .and_then(|app| {
                        app.query_selector(".cloud-tabs .chip.selected")
                            .ok()
                            .flatten()
                    })
                    .and_then(|chip| chip.dyn_into::<web_sys::HtmlElement>().ok())
                {
                    if let Some(row) = chip.parent_element() {
                        let right = chip.offset_left() + chip.offset_width() + 16;
                        if right > row.client_width() {
                            row.set_scroll_left(right - row.client_width());
                        }
                    }
                }
                for (id, value) in typed {
                    if let (Some(value), Some(input)) = (value, dom::input(id)) {
                        input.set_value(&value);
                    }
                }
            }
            Screen::Loading => {}
            Screen::Doc => self.render_doc(),
            Screen::Editor => self.render_editor(),
            Screen::Settings => {
                let theme = match self.theme {
                    Theme::System => "system",
                    Theme::Light => "light",
                    Theme::Dark => "dark",
                };
                let html = crate::settings::screen(&crate::settings::Prefs {
                    lang: crate::i18n::lang(),
                    theme,
                    dark: self.is_dark(),
                    look: &self.look,
                    style: self.style,
                    typecheck: self.luau.on,
                    host: host_is_app(),
                    extra: &if self.git_available() {
                        crate::git::settings_section(&self.git.state, git::sync_mode())
                    } else {
                        String::new()
                    },
                });
                self.set_screen(&html);
            }
        }
    }

    fn is_dark(&self) -> bool {
        match self.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => dom::window()
                .match_media("(prefers-color-scheme: dark)")
                .ok()
                .flatten()
                .is_some_and(|query| query.matches()),
        }
    }

    fn open_settings(&mut self) {
        self.close_overlay();
        self.remember_view();
        if self.screen != Screen::Settings {
            if self.screen == Screen::Doc {
                if let Some(tree) = dom::html_by_id("tree") {
                    self.tree_scroll = tree.scroll_top();
                }
            }
            self.settings_from = self.screen;
        }
        self.screen = Screen::Settings;
        self.render();
    }

    fn close_settings(&mut self) {
        self.screen = match self.settings_from {
            Screen::Doc if self.document.is_some() => Screen::Doc,
            _ => Screen::Home,
        };
        self.render();
    }

    /// Stores the look and puts its CSS in the page.
    fn save_look(&self) {
        let css = self.look.css_for(self.style);
        dom::storage_set("look", &self.look.serialize());
        dom::storage_set("look-css", &css);
        if let Some(style) = dom::by_id("look-css") {
            style.set_text_content(Some(&css));
        }
        set_bars(self.is_dark());
    }

    /// The settings screen's buttons.
    fn settings_act(&mut self, act: &str, key: &str) -> bool {
        use crate::settings::{parse_hex, Syntax};
        match act {
            "settings" => self.open_settings(),
            "settings-back" => self.close_settings(),
            "set-lang" => {
                let Some(lang) = Lang::from_code(key) else {
                    return true;
                };
                crate::i18n::set_lang(lang);
                dom::storage_set("lang", lang.code());
                if let Some(root) = dom::document().document_element() {
                    let _ = root.set_attribute("lang", lang.code());
                }
                host_set_lang(lang.code());
                self.render();
            }
            "set-theme" => {
                self.theme = match key {
                    "light" => Theme::Light,
                    "dark" => Theme::Dark,
                    _ => Theme::System,
                };
                dom::storage_set("theme", key);
                self.apply_theme();
                self.render();
            }
            "set-accent" => {
                self.look.accent = parse_hex(key);
                self.save_look();
                self.render();
            }
            "set-syntax" => {
                self.look.syntax = Syntax::from_key(key).unwrap_or(Syntax::Theme);
                self.look.overrides.clear();
                self.save_look();
                self.render();
            }
            "set-reset" => {
                self.look = crate::settings::Look::default();
                self.save_look();
                self.render();
            }
            "set-style" => {
                self.style = crate::settings::Style::from_key(key);
                dom::storage_set("style", self.style.key());
                self.apply_style();
                self.save_look();
                self.render();
            }
            "set-typecheck" => {
                let on = !self.luau.on;
                self.set_typecheck(on);
                self.render();
            }
            _ => return false,
        }
        true
    }

    /// A colour picker on the settings screen moved: recolour live, without
    /// redrawing the screen under the open picker.
    fn settings_input(&mut self, id: &str) {
        let Some(value) = dom::input(id).map(|input| input.value()) else {
            return;
        };
        let Some(rgb) = crate::settings::parse_hex(&value) else {
            return;
        };
        if id == "set-accent" {
            self.look.accent = Some(rgb);
            if let Some(app) = dom::by_id("app") {
                if let Ok(Some(on)) = app.query_selector(".swatch.on") {
                    let _ = on.class_list().remove_1("on");
                }
                if let Ok(Some(custom)) = app.query_selector(".swatch.custom") {
                    let _ = custom.class_list().add_1("on");
                }
            }
        } else if let Some(token) = id.strip_prefix("set-syn-") {
            let Some(key) = crate::settings::TOKENS
                .iter()
                .map(|t| t.1)
                .find(|key| *key == token)
            else {
                return;
            };
            self.look.set_override(key, Some(rgb));
            if let Some(label) = dom::input(id).and_then(|input| input.parent_element()) {
                let _ = label.class_list().add_1("changed");
            }
        }
        self.save_look();
    }

    fn theme_icon(&self) -> &'static str {
        match self.theme {
            Theme::System => s::CONTRAST,
            Theme::Light => s::LIGHT_MODE,
            Theme::Dark => s::DARK_MODE,
        }
    }

    /// Puts the program's style on the page (`html[data-style]`).
    fn apply_style(&self) {
        if let Some(root) = dom::document().document_element() {
            let _ = root.set_attribute("data-style", self.style.key());
        }
    }

    fn apply_theme(&self) {
        let dark = match self.theme {
            Theme::Dark => true,
            Theme::Light => false,
            Theme::System => dom::window()
                .match_media("(prefers-color-scheme: dark)")
                .ok()
                .flatten()
                .is_some_and(|query| query.matches()),
        };
        if let Some(root) = dom::document().document_element() {
            let _ = root.set_attribute("data-theme", if dark { "dark" } else { "light" });
        }
        set_bars(dark);
    }

    fn cycle_theme(&mut self) {
        self.theme = match self.theme {
            Theme::System => Theme::Light,
            Theme::Light => Theme::Dark,
            Theme::Dark => Theme::System,
        };
        let (key, label) = match self.theme {
            Theme::System => ("system", tr!("как в системе", "system")),
            Theme::Light => ("light", tr!("светлая", "light")),
            Theme::Dark => ("dark", tr!("тёмная", "dark")),
        };
        dom::storage_set("theme", key);
        self.apply_theme();
        if self.screen == Screen::Home {
            self.render();
        }
        self.snack(&trf!("Тема: {label}", "Theme: {label}"));
    }

    // ---- opening & saving ----------------------------------------------

    /// Shows the file; `false` (and a dialog) if it is not one.
    fn open(&mut self, name: &str, bytes: &[u8], writable: bool) -> bool {
        match Document::open(name, bytes) {
            Ok(document) => {
                self.cloud_target = None;
                self.pending_cloud = None;
                self.local.unsynced = false;
                self.local.pending = None;
                self.explorer = Explorer::new(document.dom());
                self.scripts = all_scripts(document.dom());
                let dialect = luau::starting_dialect(&document);
                self.document = Some(document);
                self.luau_new_document();
                self.set_dialect(dialect, false);
                self.writable = writable;
                self.tab = Tab::Tree;
                self.script_query.clear();
                self.edited_only = false;
                self.selected = None;
                self.editor = None;
                self.histories.clear();
                self.tabs.clear();
                self.views.clear();
                self.renaming = None;
                self.props_ref = None;
                self.tree_scroll = 0;
                self.list_scroll = 0;
                self.screen = Screen::Doc;
                self.close_overlay();
                self.render();
                // A script file: straight to its code.
                let script = self
                    .document
                    .as_ref()
                    .filter(|document| document.format() == Format::Script)
                    .and_then(Document::file_script);
                if let Some(script) = script {
                    self.selected = Some(script);
                    self.open_script(script);
                }
                self.git_opened();
                true
            }
            Err(err) => {
                self.screen = if self.document.is_some() {
                    Screen::Doc
                } else {
                    Screen::Home
                };
                self.render();
                self.show_dialog(&ui::dialog(
                    Some(s::ERROR),
                    tr!("Не удалось открыть", "Couldn't open"),
                    &trf!("«{}» не похож на место, модель или скрипт Roblox.<br><br><span style=\"font-family:var(--font-mono);font-size:12px\">{}</span>", "“{}” doesn't look like a Roblox place, model or script.<br><br><span style=\"font-family:var(--font-mono);font-size:12px\">{}</span>",
                        ui::esc(name),
                        ui::esc(&err)
                    ),
                    &[("dismiss", tr!("Понятно", "OK"), "text")],
                ));
                false
            }
        }
    }

    /// Saves in the file's own format, back where it came from when the
    /// host can, otherwise as a new file.
    fn save(&mut self, after: AfterSave) {
        if let Some(target) = self.cloud_target.as_ref() {
            if target.publish_only && after == AfterSave::Nothing {
                // Saving is publishing here: ask first.
                self.act_by_name("cloud-publish");
            } else {
                self.upload(target.publish_only, after);
            }
            return;
        }
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let format = document.format();
        let name = if self.writable {
            document.name().to_string()
        } else {
            document.suggested_name(format)
        };
        self.encode_and_save(name, format, self.writable, after);
    }

    fn save_as(&mut self, format: Format) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let name = document.suggested_name(format);
        self.encode_and_save(name, format, false, AfterSave::Nothing);
    }

    fn encode_and_save(&mut self, name: String, format: Format, overwrite: bool, after: AfterSave) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        match document.encode(format) {
            Ok(bytes) => {
                self.pending_save = Some((name.clone(), format, bytes.len(), after));
                save(&name, &bytes, overwrite);
            }
            Err(err) => self.snack(&trf!("Не удалось сохранить: {err}", "Couldn't save: {err}")),
        }
    }

    fn saved(&mut self, ok: bool, name: &str, message: &str, writable: bool) {
        let Some((pending_name, format, length, after)) = self.pending_save.take() else {
            return;
        };
        if !ok {
            if !message.is_empty() {
                self.snack(&trf!("Не сохранено: {message}", "Not saved: {message}"));
            }
            return;
        }
        self.writable = writable;
        let name = if name.is_empty() {
            pending_name
        } else {
            name.to_string()
        };
        // A copy saved to a file is that file now, not the Roblox place.
        self.cloud_target = None;
        let summary = if self.git.state.project.is_some() {
            self.edited_summary()
        } else {
            String::new()
        };
        self.mark_saved(
            &name,
            format,
            length,
            after,
            &trf!("Сохранено: {name}", "Saved: {name}"),
        );
        if after != AfterSave::Close {
            self.git_after_save(&summary);
        }
    }

    /// After any successful save: the document is clean as of `name`.
    fn mark_saved(
        &mut self,
        name: &str,
        format: Format,
        length: usize,
        after: AfterSave,
        message: &str,
    ) {
        if let Some(document) = self.document.as_mut() {
            document.mark_saved(name, format, length);
        }
        self.histories.clear();
        if after == AfterSave::Close {
            self.close_document();
            self.snack(message);
            return;
        }
        self.refresh_dirty();
        match self.screen {
            Screen::Doc => self.render_doc(),
            Screen::Editor => dom::set_hidden("ed-dirty", true),
            _ => {}
        }
        self.snack(message);
    }

    /// Runs action `act` on `referent`, as its sheet's chip would.
    fn act_on(&mut self, act: &str, referent: Ref) {
        if let Ok(button) = dom::document().create_element("button") {
            let _ = button.set_attribute("data-ref", &referent.value().to_string());
            self.act(act, &button);
        }
    }

    /// Runs action `act` as if a button with no data had been tapped.
    fn act_by_name(&mut self, act: &str) {
        if let Some(app) = dom::by_id("app") {
            self.act(act, &app);
        }
    }

    // ---- Roblox ----------------------------------------------------------

    fn open_cloud_place(&mut self, universe: &str, place: &str) {
        let name = self.cloud.place(universe, place).map_or_else(
            || place_file_name("", place),
            |(_, found)| place_file_name(&found.name, place),
        );
        self.cloud_loading = Some(CloudTarget {
            universe: universe.to_string(),
            place: place.to_string(),
            name: name.clone(),
            publish_only: !self.cloud.can_save(universe),
        });
        self.close_overlay();
        self.screen = Screen::Loading;
        self.set_screen(&ui::loading(&name));
        cloud_open(universe, place, &name);
    }

    fn add_place_dialog(&mut self) {
        self.show_dialog(&ui::dialog(
            Some(s::ADD),
            tr!("Добавить плейс", "Add a place"),
            tr!("<div style=\"margin-bottom:16px\">ID плейса или ссылка на игру — например, <span style=\"font-family:var(--font-mono)\">roblox.com/games/123456789</span>.</div><label class=\"field\"><input id=\"cloud-place\" type=\"text\" inputmode=\"url\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"123456789\"><span class=\"lbl\">Плейс</span></label>", "<div style=\"margin-bottom:16px\">A place ID or a game link — for example, <span style=\"font-family:var(--font-mono)\">roblox.com/games/123456789</span>.</div><label class=\"field\"><input id=\"cloud-place\" type=\"text\" inputmode=\"url\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" placeholder=\"123456789\"><span class=\"lbl\">Place</span></label>"),
            &[("dismiss", tr!("Отмена", "Cancel"), "text"), ("cloud-add-ok", tr!("Добавить", "Add"), "text")],
        ));
        if let Some(input) = dom::input("cloud-place") {
            let _ = input.focus();
        }
    }

    fn add_place(&mut self) {
        let text = dom::input("cloud-place")
            .map(|input| input.value())
            .unwrap_or_default();
        self.close_overlay();
        match place_id_from(&text) {
            Some(place) => cloud_add_place(&place),
            None => self.snack(tr!(
                "Не вижу ID плейса — нужны цифры",
                "No place ID found — digits are needed"
            )),
        }
    }

    fn close_document(&mut self) {
        let from_cloud = self.cloud_target.take().is_some();
        self.pending_cloud = None;
        self.local.unsynced = false;
        self.local.pending = None;
        self.pick = None;
        self.document = None;
        self.editor = None;
        self.histories.clear();
        self.tabs.clear();
        self.views.clear();
        self.renaming = None;
        self.scripts.clear();
        // The checker's picture of the place (its types can run to
        // megabytes), its findings and the texts it was asked about.
        self.luau_new_document();
        self.completion = None;
        self.explorer = Explorer::default();
        self.screen = if from_cloud {
            Screen::Cloud
        } else {
            Screen::Home
        };
        self.close_overlay();
        self.render();
    }

    fn request_close(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        if !document.is_dirty() {
            self.close_document();
            return;
        }
        let count = document.edited_count();
        let what = match (count, document.structure_dirty()) {
            (0, _) => tr!("Объекты изменены", "Objects changed").to_string(),
            (count, false) => trf!(
                "Изменено: {}",
                "Changed: {}",
                plural(count, "скрипт", "скрипта", "скриптов")
            ),
            (count, true) => trf!(
                "Изменены объекты и {}",
                "Changed objects and {}",
                plural(count, "скрипт", "скрипта", "скриптов")
            ),
        };
        self.show_dialog(&ui::dialog(
            Some(s::SAVE),
            tr!("Сохранить изменения?", "Save changes?"),
            &trf!(
                "{what}. Если закрыть без сохранения, правки пропадут.",
                "{what}. If you close without saving, the edits will be lost."
            ),
            &[
                ("dismiss", tr!("Отмена", "Cancel"), "text"),
                (
                    "discard-close",
                    tr!("Не сохранять", "Don't save"),
                    "text danger",
                ),
                ("save-close", tr!("Сохранить", "Save"), "filled"),
            ],
        ));
    }

    // ---- the document screen -------------------------------------------

    fn render_doc(&mut self) {
        let Some(document) = self.document.as_ref() else {
            self.screen = Screen::Home;
            self.render();
            return;
        };
        let query = match self.tab {
            Tab::Tree => self.explorer.query().to_string(),
            Tab::Scripts => self.script_query.clone(),
        };
        let html = if self.desktop {
            let git = self.git.state.available.then(|| {
                (
                    self.git.pane,
                    self.git.state.project.as_ref().map_or(0, |p| p.changes),
                )
            });
            crate::desk_ui::desk_screen(
                document,
                self.tab,
                &query,
                self.scripts.len(),
                self.bottom,
                git,
            )
        } else {
            ui::document_screen(document, self.tab, &query, self.scripts.len())
        };
        self.remember_view();
        self.renaming = None;
        self.set_screen(&html);
        let git_pane = self.desktop && self.git.pane && self.git.state.available;
        match self.tab {
            _ if git_pane => self.draw_git_pane(),
            Tab::Tree => {
                dom::set_html("chips", &ui::tree_chips(&self.explorer));
                self.drawn_rows = (usize::MAX, 0);
                self.size_tree();
                if let Some(tree) = dom::html_by_id("tree") {
                    tree.set_scroll_top(self.tree_scroll);
                }
                self.draw_tree();
            }
            Tab::Scripts => {
                self.draw_script_list();
                if let Some(list) = dom::html_by_id("slist") {
                    list.set_scroll_top(self.list_scroll);
                }
            }
        }
        if self.desktop {
            self.draw_desk_panes();
            self.draw_bottom();
            self.draw_luau_status();
            self.draw_caret_status();
        }
        self.local_title();
    }

    fn size_tree(&self) {
        let height = self.explorer.rows().len() as f64 * row_height() + 24.0;
        dom::set_style_id("spacer", "height", &format!("{height}px"));
    }

    /// Draws the tree rows in view, if they changed.
    fn draw_tree(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let Some(tree) = dom::html_by_id("tree") else {
            return;
        };
        let top = f64::from(tree.scroll_top());
        let height = f64::from(tree.client_height()).max(400.0);
        let first = (top / row_height()).floor() as usize;
        let last = ((top + height) / row_height()).ceil() as usize;
        let (drawn_start, drawn_end) = self.drawn_rows;
        if drawn_start != usize::MAX && first >= drawn_start && last <= drawn_end {
            return;
        }
        let start = first.saturating_sub(12);
        let end = (last + 12).min(self.explorer.rows().len());
        self.drawn_rows = (start, end);
        let html = ui::tree_rows(document, &self.explorer, start..end, self.selected);
        dom::set_html("spacer", &html);
    }

    fn refresh_tree(&mut self) {
        dom::set_html("chips", &ui::tree_chips(&self.explorer));
        self.size_tree();
        self.drawn_rows = (usize::MAX, 0);
        self.draw_tree();
    }

    fn scroll_tree_to(&mut self, index: usize) {
        if let Some(tree) = dom::html_by_id("tree") {
            let height = f64::from(tree.client_height());
            let y = index as f64 * row_height() - height / 2.0 + row_height() / 2.0;
            tree.set_scroll_top(y.max(0.0) as i32);
        }
        self.drawn_rows = (usize::MAX, 0);
        self.draw_tree();
    }

    fn draw_script_list(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let query = self.script_query.trim().to_lowercase();
        let shown = ui::filter_scripts(document, &self.scripts, &query, self.edited_only);
        dom::set_html(
            "chips",
            &ui::script_chips(self.edited_only, shown.len(), self.scripts.len()),
        );
        dom::set_html("slist", &ui::script_list(document, &shown, &query));
    }

    fn switch_tab(&mut self, tab: Tab) {
        if self.git.pane {
            self.git.pane = false;
            self.tab = tab;
            self.render_doc();
            return;
        }
        if self.tab == tab {
            // A second tap on the current tab scrolls it to the top.
            let id = if tab == Tab::Tree { "tree" } else { "slist" };
            if let Some(element) = dom::html_by_id(id) {
                element.set_scroll_top(0);
            }
            return;
        }
        self.remember_scroll();
        self.tab = tab;
        self.render_doc();
    }

    fn remember_scroll(&mut self) {
        if let Some(tree) = dom::html_by_id("tree") {
            self.tree_scroll = tree.scroll_top();
        }
        if let Some(list) = dom::html_by_id("slist") {
            self.list_scroll = list.scroll_top();
        }
    }

    fn select(&mut self, referent: Ref) {
        if self.desktop && self.screen == Screen::Doc {
            self.desk_select(referent);
            return;
        }
        self.selected = Some(referent);
        self.drawn_rows = (usize::MAX, 0);
        self.draw_tree();
    }

    fn reveal(&mut self, referent: Ref) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let index = self.explorer.reveal(document.dom(), referent);
        self.selected = Some(referent);
        self.close_overlay();
        if self.screen != Screen::Doc || self.tab != Tab::Tree {
            if !self.desktop {
                self.leave_editor();
            }
            self.tab = Tab::Tree;
            self.screen = Screen::Doc;
            self.render_doc();
        } else {
            self.refresh_tree();
            if let Some(input) = dom::input("q") {
                input.set_value("");
            }
            dom::set_hidden("clear-q", true);
        }
        if let Some(index) = index {
            self.scroll_tree_to(index);
        }
        if self.desktop {
            self.props_ref = None;
            self.desk_select(referent);
        }
    }

    fn tap_row(&mut self, referent: Ref) {
        if self.desktop {
            // A click selects; the twisty or a double-click opens.
            self.desk_select(referent);
            return;
        }
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let dom_ = document.dom();
        let Some(instance) = dom_.get(referent) else {
            return;
        };
        let is_script = crate::document::is_script_class(instance.class());
        let has_children = !instance.children().is_empty();
        if is_script {
            self.selected = Some(referent);
            self.open_script(referent);
        } else if has_children && !self.explorer.is_filtered() {
            self.selected = Some(referent);
            self.explorer.toggle(document.dom(), referent);
            self.refresh_tree();
        } else {
            self.select(referent);
            self.open_sheet(referent);
        }
    }

    fn open_sheet(&mut self, referent: Ref) {
        self.show_sheet(referent, true);
    }

    fn close_overlay(&mut self) {
        self.sheet_ref = None;
        self.edit_target = None;
        self.git.dialog = false;
        self.git.clone = false;
        if self.overlay != Overlay::None {
            dom::set_html("overlay", "");
            self.overlay = Overlay::None;
        }
    }

    fn show_dialog(&mut self, html: &str) {
        dom::set_html("overlay", html);
        self.overlay = Overlay::Dialog;
    }

    fn show_menu(&mut self, items: &[Option<ui::MenuItem<'_>>]) {
        let top = dom::by_id("app")
            .and_then(|app| app.query_selector(".top-bar").ok().flatten())
            .map_or(56.0, |bar| bar.get_bounding_client_rect().bottom() - 8.0);
        dom::set_html("overlay", &ui::menu(items, top));
        self.overlay = Overlay::Menu;
    }

    fn snack(&mut self, message: &str) {
        self.show_snack(message, None);
    }

    fn clear_snack(&mut self) {
        if let Some(timer) = self.snack_timer.take() {
            dom::clear_timeout(timer);
        }
        dom::set_html("snack", "");
    }

    fn snack_action(&mut self, message: &str, act: &str, label: &str) {
        self.show_snack(message, Some((act, label)));
    }

    fn show_snack(&mut self, message: &str, action: Option<(&str, &str)>) {
        if let Some(timer) = self.snack_timer.take() {
            dom::clear_timeout(timer);
        }
        dom::set_html("snack", &ui::snackbar(message, action));
        let lift = if self.desktop {
            "0px".to_string()
        } else if self.screen == Screen::Doc {
            "80px".to_string()
        } else if self.screen == Screen::Editor {
            // Above the key bar (and the suggestions over it), so a note
            // never covers the keys the user is pressing.
            let top = ["suggest", "keys"]
                .iter()
                .filter_map(|id| dom::html_by_id(id))
                .filter(|element| !element.hidden())
                .map(|element| element.get_bounding_client_rect().top())
                .fold(f64::INFINITY, f64::min);
            let height = dom::window()
                .inner_height()
                .ok()
                .and_then(|height| height.as_f64())
                .unwrap_or(0.0);
            if top.is_finite() && height > top {
                format!("{}px", (height - top - 8.0).max(0.0).round())
            } else {
                "0px".to_string()
            }
        } else {
            "0px".to_string()
        };
        dom::set_style_id("snack", "--snack-lift", &lift);
        self.snack_timer = Some(dom::timeout(3200, || {
            dom::set_html("snack", "");
            with_app(|app| app.snack_timer = None);
        }));
    }

    fn refresh_dirty(&self) {
        if let Some(document) = self.document.as_ref() {
            dom::set_html("doc-titles", &ui::doc_titles(document));
            dom::set_disabled("doc-undo", !document.can_undo());
            dom::set_hidden("doc-redo", !document.can_redo());
        }
        self.local_title();
    }

    // ---- the editor ----------------------------------------------------

    fn open_script(&mut self, referent: Ref) {
        if self.desktop && self.screen == Screen::Doc {
            self.close_overlay();
            self.desk_select(referent);
            return;
        }
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let Some(text) = document.source(referent) else {
            return;
        };
        self.remember_scroll();
        self.close_overlay();
        let history = self.histories.remove(&referent).unwrap_or_default();
        self.editor = Some(Editor::new(referent, text, history));
        self.screen = Screen::Editor;
        self.render_editor();
    }

    fn render_editor(&mut self) {
        let (Some(document), Some(editor)) = (self.document.as_ref(), self.editor.as_mut()) else {
            return;
        };
        dom::set_html("app", &ui::editor_screen(document, editor.referent));
        editor.mount(self.font_size);
        self.completion = None;
        self.update_editor_buttons();
        self.luau_attach();
        if self.complete_on {
            // Read the API dump now, while the user reads the script,
            // rather than on the first key press.
            dom::timeout(400, || {
                let _ = Api::shared();
            });
        }
    }

    fn leave_editor(&mut self) {
        self.completion = None;
        if let Some(editor) = self.editor.take() {
            self.histories.insert(editor.referent, editor.history);
        }
    }

    fn close_editor(&mut self) {
        self.leave_editor();
        self.screen = Screen::Doc;
        self.render_doc();
        if let Some(referent) = self.selected {
            if self.tab == Tab::Tree {
                if let Some(index) = self.explorer.index_of(referent) {
                    let visible = dom::html_by_id("tree").is_some_and(|tree| {
                        let top = f64::from(tree.scroll_top());
                        let y = index as f64 * row_height();
                        y >= top && y <= top + f64::from(tree.client_height()) - row_height()
                    });
                    if !visible {
                        self.scroll_tree_to(index);
                    }
                }
            }
        }
    }

    /// After any change to the editor's text: store it in the document and
    /// update the marks that say it is edited.
    fn after_edit(&mut self) {
        let (Some(document), Some(editor)) = (self.document.as_mut(), self.editor.as_ref()) else {
            return;
        };
        let was_edited = document.is_edited(editor.referent);
        document.set_source(editor.referent, &editor.text);
        let edited = document.is_edited(editor.referent);
        dom::set_hidden("ed-dirty", !edited);
        self.update_editor_buttons();
        self.luau_after_edit();
        if self.desktop && edited != was_edited {
            // The tree's "edited" mark and the title's dot.
            self.refresh_dirty();
            self.draw_scripts_seg();
            self.drawn_rows = (usize::MAX, 0);
            self.draw_tree();
        }
    }

    // ---- autocomplete ----------------------------------------------------

    /// Suggestions for the word at the caret, or none.
    fn refresh_completion(&mut self) {
        let found = (|| {
            if !self.complete_on {
                return None;
            }
            let editor = self.editor.as_ref()?;
            if editor.find_open {
                return None;
            }
            let caret = editor.caret()?;
            let document = self.document.as_ref()?;
            let class =
                script_kind(document.dom(), editor.referent).map_or("Script", |kind| match kind {
                    ScriptKind::Server => "Script",
                    ScriptKind::Client => "LocalScript",
                    ScriptKind::Module => "ModuleScript",
                });
            let world = World {
                dom: document.dom(),
                script: Some(editor.referent),
            };
            let completion = complete_with(
                &editor.text,
                caret,
                class,
                Api::shared(),
                Some(world),
                Some(editor.line_state_at(caret)),
            )?;
            Some((completion, caret))
        })();
        match found {
            Some((completion, caret)) => {
                dom::set_html("suggest", &ui::suggestions(&completion, 0));
                dom::set_hidden("suggest", false);
                // Back to the first chip, only if the strip was scrolled:
                // setting a scroll position makes the browser lay out the
                // page there and then, the whole script's textarea included,
                // on every key.
                if std::mem::take(&mut self.suggest_scrolled) {
                    if let Some(strip) = dom::html_by_id("suggest") {
                        strip.set_scroll_left(0);
                        strip.set_scroll_top(0);
                    }
                }
                self.completion = Some((completion, caret, 0));
                if self.desktop {
                    self.place_popup();
                }
            }
            None => self.hide_completion(),
        }
    }

    fn hide_completion(&mut self) {
        if self.completion.take().is_some() {
            self.suggest_scrolled = false;
            dom::set_hidden("suggest", true);
            dom::set_html("suggest", "");
        }
    }

    /// Alt+↑/↓ on a keyboard: which chip Tab takes.
    fn move_completion(&mut self, forward: bool) {
        let Some((completion, _, selected)) = self.completion.as_mut() else {
            return;
        };
        let count = completion.items.len().min(120);
        if count == 0 {
            return;
        }
        *selected = if forward {
            (*selected + 1) % count
        } else {
            (*selected + count - 1) % count
        };
        dom::set_html("suggest", &ui::suggestions(completion, *selected));
        if self.desktop {
            self.scroll_popup();
            return;
        }
        if let Some(chip) =
            dom::by_id("suggest").and_then(|strip| strip.query_selector(".sg.on").ok().flatten())
        {
            chip.scroll_into_view_with_bool(false);
        }
    }

    /// Types suggestion `index` over the word at the caret.
    fn accept_completion(&mut self, index: usize) {
        let Some((completion, _, _)) = self.completion.take() else {
            return;
        };
        dom::set_hidden("suggest", true);
        dom::set_html("suggest", "");
        let Some(item) = completion.items.get(index) else {
            return;
        };
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.text.len() < completion.end {
            return;
        }
        let caret = completion.start + item.insert.len() - item.back.min(item.insert.len());
        editor.replace(
            completion.start,
            completion.end,
            &item.insert,
            (caret, caret),
        );
        self.after_edit();
    }

    fn update_editor_buttons(&self) {
        if let Some(editor) = self.editor.as_ref() {
            dom::set_disabled("b-undo", !editor.history.can_undo());
            dom::set_disabled("b-redo", !editor.history.can_redo());
            dom::toggle_class("b-case", "selected", editor.case_sensitive);
            dom::toggle_class("b-find", "selected", editor.find_open);
        }
    }

    fn open_find(&mut self) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.find_open {
            if let Some(input) = dom::input("fq") {
                let _ = input.focus();
                input.select();
            }
            return;
        }
        dom::set_hidden("find", false);
        editor.open_find();
        if let Some(input) = dom::input("fq") {
            let _ = input.focus();
            input.select();
        }
        editor.view_moved();
        editor.draw(true);
        self.update_editor_buttons();
    }

    fn close_find(&mut self) {
        if let Some(editor) = self.editor.as_mut() {
            editor.close_find();
            dom::set_hidden("find", true);
            editor.view_moved();
            editor.draw(true);
        }
        self.update_editor_buttons();
    }

    fn set_font_size(&mut self, size: f64) {
        self.font_size = size.clamp(9.0, 24.0);
        dom::storage_set("code-size", &self.font_size.to_string());
        if let Some(editor) = self.editor.as_mut() {
            editor.apply_font(self.font_size);
        }
    }

    fn go_to_line_dialog(&mut self) {
        let lines = self.editor.as_ref().map_or(1, Editor::line_count);
        self.show_dialog(&ui::dialog(
            None,
            tr!("Перейти к строке", "Go to line"),
            &trf!("<label class=\"field\"><input id=\"goto\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"{lines}\" placeholder=\"1 – {lines}\"><span class=\"lbl\">Номер строки</span></label>", "<label class=\"field\"><input id=\"goto\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"{lines}\" placeholder=\"1 – {lines}\"><span class=\"lbl\">Line number</span></label>"
            ),
            &[("dismiss", tr!("Отмена", "Cancel"), "text"), ("goto-ok", tr!("Перейти", "Go"), "text")],
        ));
        if let Some(input) = dom::input("goto") {
            let _ = input.focus();
        }
    }

    fn go_to_line(&mut self) {
        let line = dom::input("goto")
            .and_then(|input| input.value().trim().parse::<usize>().ok())
            .unwrap_or(0);
        self.close_overlay();
        if line > 0 {
            if let Some(editor) = self.editor.as_mut() {
                editor.go_to_line(line);
                if let Some(textarea) = dom::textarea("ta") {
                    let _ = textarea.focus();
                }
            }
        }
    }

    /// The key bar's selection keys and "copy the whole script". Copies
    /// take the editor's own text through the host, so they hold every
    /// selected line, not just what the screen shows.
    fn selection_key(&mut self, key: &str) {
        self.hide_completion();
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let message: String = match key {
            "mark" => {
                if editor.mark() {
                    let (start, end) = editor_selection_lines(editor);
                    trf!(
                        "Выделены строки {start}–{end} — нажмите «Копировать»",
                        "Lines {start}–{end} selected — tap “Copy”"
                    )
                } else {
                    tr!(
                        "Начало отмечено. Прокрутите, коснитесь конца и снова нажмите эту кнопку",
                        "Start marked. Scroll, tap where it ends and press this key again"
                    )
                    .to_string()
                }
            }
            "all" => {
                editor.select_all();
                trf!(
                    "Выделен весь скрипт · {}",
                    "Whole script selected · {}",
                    plural(editor.line_count(), "строка", "строки", "строк")
                )
            }
            "copy" => match editor.selected_text().map(str::to_string) {
                Some(text) => {
                    copy(&text);
                    let lines = text.lines().count().max(1);
                    trf!(
                        "Скопировано: {}",
                        "Copied: {}",
                        plural(lines, "строка", "строки", "строк")
                    )
                }
                None => {
                    copy(&editor.text);
                    trf!(
                        "Ничего не выделено — скопирован весь скрипт ({})",
                        "Nothing selected — copied the whole script ({})",
                        plural(editor.line_count(), "строка", "строки", "строк")
                    )
                }
            },
            "copy-all" => {
                copy(&editor.text);
                trf!(
                    "Скопирован весь скрипт · {}",
                    "Copied the whole script · {}",
                    plural(editor.line_count(), "строка", "строки", "строк")
                )
            }
            _ => return,
        };
        let marking = editor.anchor.is_some();
        dom::toggle_class("k-mark", "on", marking);
        self.snack(&message);
    }

    fn select_lines_dialog(&mut self) {
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        let lines = editor.line_count();
        let (from, to) = editor_selection_lines(editor);
        self.show_dialog(&ui::dialog(
            None,
            tr!("Выделить строки", "Select lines"),
            &trf!(
                "<div class=\"field-grid\"><label class=\"field\"><input id=\"sel-from\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"{lines}\" value=\"{from}\" enterkeyhint=\"next\"><span class=\"lbl\">С строки</span></label><label class=\"field\"><input id=\"sel-to\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"{lines}\" value=\"{to}\"><span class=\"lbl\">По строку</span></label></div><div class=\"notes-opt\">Всего строк: {lines}. Потом — «Копировать» на панели под кодом.</div>",
                "<div class=\"field-grid\"><label class=\"field\"><input id=\"sel-from\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"{lines}\" value=\"{from}\" enterkeyhint=\"next\"><span class=\"lbl\">From line</span></label><label class=\"field\"><input id=\"sel-to\" type=\"number\" inputmode=\"numeric\" min=\"1\" max=\"{lines}\" value=\"{to}\"><span class=\"lbl\">To line</span></label></div><div class=\"notes-opt\">{lines} lines in all. Then tap “Copy” on the bar under the code.</div>"
            ),
            &[
                ("dismiss", tr!("Отмена", "Cancel"), "text"),
                ("select-lines-ok", tr!("Выделить", "Select"), "text"),
            ],
        ));
        if let Some(input) = dom::input("sel-from") {
            let _ = input.focus();
            input.select();
        }
    }

    fn select_lines(&mut self) {
        let read = |id: &str| {
            dom::input(id)
                .and_then(|input| input.value().trim().parse::<usize>().ok())
                .unwrap_or(0)
        };
        let (from, to) = (read("sel-from"), read("sel-to"));
        self.close_overlay();
        if from == 0 || to == 0 {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        editor.select_lines(from, to);
        if let Some(textarea) = dom::textarea("ta") {
            let _ = textarea.focus();
        }
        dom::toggle_class("k-mark", "on", false);
        let (start, end) = editor_selection_lines(editor);
        self.snack(&trf!(
            "Выделены строки {start}–{end}",
            "Lines {start}–{end} selected"
        ));
    }

    fn revert_script(&mut self) {
        self.close_overlay();
        let (Some(document), Some(editor)) = (self.document.as_mut(), self.editor.as_mut()) else {
            return;
        };
        if let Some(original) = document.revert(editor.referent) {
            let length = editor.text.len();
            editor.replace(0, length, &original, (0, 0));
            document.set_source(editor.referent, &editor.text);
            dom::set_hidden("ed-dirty", true);
            self.update_editor_buttons();
            self.snack(tr!("Изменения скрипта отменены", "Script changes reverted"));
        }
    }

    // ---- dispatch ------------------------------------------------------

    fn act(&mut self, act: &str, element: &Element) {
        let referent = element
            .get_attribute("data-ref")
            .and_then(|value| value.parse::<u32>().ok())
            .map(Ref::new);
        if self.edit_act(act, element, referent) {
            return;
        }
        if act == "tab-git" || act.starts_with("git-") {
            self.git_act(act, element);
            return;
        }
        match act {
            "pick" => pick(),
            "cloud" => {
                self.screen = Screen::Cloud;
                self.render();
            }
            "cloud-back" => {
                self.screen = Screen::Home;
                self.render();
            }
            "cloud-dashboard" => {
                self.close_overlay();
                open_url(ui::CREDENTIALS_URL);
            }
            "cloud-connect" => {
                let key = dom::input("cloud-key")
                    .map(|input| input.value().trim().to_string())
                    .unwrap_or_default();
                self.accounts_before = self.cloud.accounts.len();
                if key.is_empty() {
                    self.snack(tr!("Сначала вставьте API-ключ", "Paste an API key first"));
                    if let Some(input) = dom::input("cloud-key") {
                        let _ = input.focus();
                    }
                } else {
                    if let Some(input) = dom::input("cloud-key") {
                        let _ = input.blur();
                    }
                    cloud_connect(&key);
                }
            }
            "cloud-refresh" => {
                self.close_overlay();
                cloud_refresh();
            }
            "cloud-menu" => self.show_menu(&[
                Some(("cloud-add", s::ADD, tr!("Открыть плейс по ID", "Open a place by ID"), "")),
                self.cloud.is_cookie().then_some((
                    "cloud-key-add",
                    s::KEY,
                    if self.cloud.has_key {
                        tr!("Заменить API-ключ", "Replace the API key")
                    } else {
                        tr!("Добавить API-ключ", "Add an API key")
                    },
                    "",
                )),
                (self.cloud.is_cookie() && self.cloud.has_key).then_some((
                    "cloud-key-remove",
                    s::DELETE,
                    tr!("Убрать API-ключ", "Remove the API key"),
                    "",
                )),
                Some(("cloud-new-account", s::PERSON_ADD, tr!("Добавить аккаунт", "Add account"), "")),
                Some(("cloud-dashboard", s::OPEN_IN_NEW, "Creator Dashboard", "")),
                None,
                Some(("cloud-disconnect", s::LOGOUT, tr!("Выйти из этого аккаунта", "Sign out of this account"), "")),
            ]),
            "cloud-accounts" => {
                let accounts = self.cloud.accounts.clone();
                let acts: Vec<String> = accounts
                    .iter()
                    .map(|account| format!("cloud-switch:{}", account.id))
                    .collect();
                let mut items: Vec<Option<ui::MenuItem<'_>>> = accounts
                    .iter()
                    .zip(&acts)
                    .map(|(account, act)| {
                        Some((
                            act.as_str(),
                            if account.active {
                                s::CHECK_CIRCLE
                            } else {
                                s::ACCOUNT_CIRCLE
                            },
                            account.label.as_str(),
                            if account.kind == "cookie" {
                                tr!("вход", "sign-in")
                            } else {
                                tr!("ключ", "key")
                            },
                        ))
                    })
                    .collect();
                items.push(None);
                items.push(Some(("cloud-new-account", s::PERSON_ADD, tr!("Добавить аккаунт", "Add account"), "")));
                self.show_menu(&items);
            }
            act if act.starts_with("cloud-switch:") => {
                self.close_overlay();
                let id = &act["cloud-switch:".len()..];
                let active = self.cloud.accounts.iter().any(|a| a.id == id && a.active);
                if !active {
                    self.cloud_view = CloudView::default();
                    cloud_switch(id);
                }
            }
            "cloud-new-account" => {
                self.close_overlay();
                self.accounts_before = self.cloud.accounts.len();
                self.cloud_view.adding = true;
                self.render();
            }
            "cloud-add-cancel" => {
                self.cloud_view.adding = false;
                self.render();
            }
            "cloud-login" => {
                self.accounts_before = self.cloud.accounts.len();
                cloud_login();
            }
            "cloud-connect-cookie" => {
                let cookie = dom::input("cloud-cookie")
                    .map(|input| input.value().trim().to_string())
                    .unwrap_or_default();
                if cookie.len() < 50 {
                    self.snack(tr!("Вставьте значение cookie .ROBLOSECURITY целиком", "Paste the whole .ROBLOSECURITY cookie value"));
                } else {
                    if let Some(input) = dom::input("cloud-cookie") {
                        let _ = input.blur();
                    }
                    self.accounts_before = self.cloud.accounts.len();
                    cloud_connect_cookie(&cookie);
                }
            }
            "cloud-section" => {
                let key = element.get_attribute("data-key").unwrap_or_default();
                self.cloud_view.section = Section::from_key(&key);
                self.cloud_view.group = None;
                self.render();
            }
            "cloud-group" => {
                let id = element.get_attribute("data-key").unwrap_or_default();
                let loaded = self
                    .cloud
                    .groups
                    .iter()
                    .any(|group| group.id == id && group.loaded);
                self.cloud_view.group = Some(id.clone());
                self.render();
                if !loaded {
                    cloud_group(&id);
                }
            }
            "cloud-group-back" => {
                self.cloud_view.group = None;
                self.render();
            }
            "cloud-add" => self.add_place_dialog(),
            "cloud-add-ok" => self.add_place(),
            "cloud-disconnect" => self.show_dialog(&ui::dialog(
                Some(s::LOGOUT),
                tr!("Выйти из аккаунта?", "Sign out?"),
                if self.cloud.is_cookie() {
                    tr!("Сеанс будет удалён с телефона. Другие аккаунты останутся.", "The session will be removed from the phone. Other accounts stay.")
                } else {
                    tr!("Ключ будет удалён с телефона, другие аккаунты останутся. Сам ключ в Roblox продолжит действовать — отзовите его в Creator Dashboard, если он больше не нужен.", "The key will be removed from the phone; other accounts stay. The key itself keeps working in Roblox — revoke it in Creator Dashboard if you no longer need it.")
                },
                &[("dismiss", tr!("Отмена", "Cancel"), "text"), ("cloud-disconnect-ok", tr!("Выйти", "Sign out"), "text danger")],
            )),
            "cloud-disconnect-ok" => {
                self.close_overlay();
                self.cloud_view = CloudView::default();
                cloud_disconnect();
            }
            "cloud-open" => {
                let universe = element.get_attribute("data-u").unwrap_or_default();
                let place = element.get_attribute("data-p").unwrap_or_default();
                if !universe.is_empty() && !place.is_empty() {
                    self.open_place(&universe, &place);
                }
            }
            "local-open" | "local-pick-local" | "local-pick-cloud" | "local-delete"
            | "local-delete-ok" | "local-save" => self.local_act(act, element),
            "cloud-save" | "cloud-save-notes" | "cloud-notes-ok" | "cloud-publish"
            | "cloud-publish-ok" | "cloud-save-as" | "cloud-publish-as" | "cloud-pick"
            | "cloud-pick-back" | "cloud-pick-group" | "cloud-pick-id" | "cloud-pick-id-ok"
            | "cloud-as-ok" | "cloud-key-add" | "cloud-key-add-ok" | "cloud-key-remove"
            | "cloud-key-remove-ok" => self.cloud_save_act(act, element),
            "recent" => {
                if let Some(id) = element.get_attribute("data-id") {
                    // A place from the account: downloaded again (or its
                    // local copy).
                    match crate::local::parse_recent_id(&id) {
                        Some((universe, place)) => self.open_place(&universe, &place),
                        None => open_recent(&id),
                    }
                }
            }
            "theme" => {
                self.close_overlay();
                self.cycle_theme();
            }
            "settings" | "settings-back" | "set-lang" | "set-theme" | "set-accent"
            | "set-syntax" | "set-reset" | "set-style" | "set-typecheck" => {
                let key = element.get_attribute("data-key").unwrap_or_default();
                self.settings_act(act, &key);
            }
            "about" => self.show_dialog(&ui::dialog(
                Some(s::ACCOUNT_TREE),
                "RobloxExplorer",
                tr!("Просмотр мест и моделей Roblox (.rbxl, .rbxm, .rbxlx, .rbxmx) и скриптов (.lua, .luau): иерархия Explorer, свойства объектов и редактор скриптов Luau и Lua 5.5 с подсветкой.<br><br>Написано на Rust поверх парсеров rbx-native. Иконки — Material Symbols (Apache 2.0). Проверка типов — Luau 0.746 (MIT, официальный исходный код) с типами Roblox из luau-lsp (MIT). Проверка синтаксиса Lua — Lua 5.5.1 (MIT, lua.org). Форматирование — StyLua (MPL-2.0).", "View and edit Roblox places and models (.rbxl, .rbxm, .rbxlx, .rbxmx) and scripts (.lua, .luau): the Explorer hierarchy, object properties and a Luau and Lua 5.5 script editor with highlighting.<br><br>Written in Rust on top of the rbx-native parsers. Icons: Material Symbols (Apache 2.0). Type checking: Luau 0.746 (MIT, the official source) with Roblox types from luau-lsp (MIT). Lua syntax checking: Lua 5.5.1 (MIT, lua.org). Formatting: StyLua (MPL-2.0)."),
                &[("dismiss", tr!("Закрыть", "Close"), "text")],
            )),
            "dismiss" => self.dismiss(),
            "close-sheet" => self.close_overlay(),
            "close-doc" => self.request_close(),
            "discard-close" => self.close_document(),
            "save-close" => {
                self.close_overlay();
                self.save(AfterSave::Close);
            }
            "save" => {
                self.close_overlay();
                let dirty = self.document.as_ref().is_some_and(Document::is_dirty);
                let unsynced = self.local.unsynced && self.cloud_target.is_some();
                if !dirty && !unsynced && (self.writable || self.cloud_target.is_some()) {
                    self.snack(if self.cloud_target.is_some() {
                        tr!("Изменений нет — плейс уже сохранён в Roblox", "No changes — the place is already saved to Roblox")
                    } else {
                        tr!("Изменений нет — файл уже сохранён", "No changes — the file is already saved")
                    });
                } else {
                    self.save(AfterSave::Nothing);
                }
            }
            "doc-menu" => {
                let all = self.explorer.all_services();
                let mut items = self.cloud_menu_items();
                if !items.is_empty() {
                    items.push(None);
                }
                if self.git_available() {
                    items.push(Some(("tab-git", s::FORK, tr!("Git и GitHub", "Git and GitHub"), "")));
                }
                items.extend([
                    Some(("save-as", s::SAVE_AS, tr!("Сохранить копию…", "Save a copy…"), "")),
                    None,
                    Some((
                        "all-services",
                        if all { s::VISIBILITY_OFF } else { s::VISIBILITY },
                        if all {
                            tr!("Скрыть служебные", "Hide services")
                        } else {
                            tr!("Показать все службы", "Show all services")
                        },
                        "",
                    )),
                    Some(("theme", s::CONTRAST, tr!("Сменить тему", "Change theme"), "")),
                    Some(("settings", s::SETTINGS, tr!("Настройки", "Settings"), "")),
                    None,
                    Some(("close-doc", s::CLOSE, tr!("Закрыть файл", "Close file"), "")),
                ]);
                self.show_menu(&items);
            }
            "save-as" => {
                self.save_as_format = self
                    .document
                    .as_ref()
                    .map_or(Format::Binary, Document::format);
                self.show_save_as();
            }
            "fmt-binary" => {
                self.save_as_format = Format::Binary;
                self.show_save_as();
            }
            "fmt-xml" => {
                self.save_as_format = Format::Xml;
                self.show_save_as();
            }
            "fmt-script" => {
                self.save_as_format = Format::Script;
                self.show_save_as();
            }
            "save-as-ok" => {
                self.close_overlay();
                self.save_as(self.save_as_format);
            }
            "all-services" => {
                self.close_overlay();
                if let Some(document) = self.document.as_ref() {
                    let all = !self.explorer.all_services();
                    self.explorer.set_all_services(document.dom(), all);
                    self.refresh_tree();
                }
            }
            "tab-tree" => self.switch_tab(Tab::Tree),
            "tab-scripts" => self.switch_tab(Tab::Scripts),
            "clear-q" => {
                if let Some(input) = dom::input("q") {
                    input.set_value("");
                    let _ = input.focus();
                }
                self.on_input("q");
            }
            "scripts-only" => {
                if let Some(document) = self.document.as_ref() {
                    let on = !self.explorer.scripts_only();
                    self.explorer.set_scripts_only(document.dom(), on);
                    if let Some(tree) = dom::html_by_id("tree") {
                        tree.set_scroll_top(0);
                    }
                    self.refresh_tree();
                }
            }
            "collapse-all" => {
                if let Some(document) = self.document.as_ref() {
                    self.explorer.collapse_all(document.dom());
                    self.refresh_tree();
                }
            }
            "edited-only" => {
                self.edited_only = !self.edited_only;
                self.draw_script_list();
            }
            "row" => {
                if let Some(referent) = referent {
                    self.tap_row(referent);
                }
            }
            "twisty" => {
                if let (Some(referent), Some(document)) = (referent, self.document.as_ref()) {
                    self.explorer.toggle(document.dom(), referent);
                    self.refresh_tree();
                }
            }
            "info" => {
                if let Some(referent) = referent {
                    if self.screen == Screen::Doc && self.tab == Tab::Tree {
                        self.select(referent);
                    }
                    self.open_sheet(referent);
                }
            }
            "open-script" => {
                if let Some(referent) = referent {
                    self.selected = Some(referent);
                    self.open_script(referent);
                }
            }
            "reveal" => {
                if let Some(referent) = referent {
                    self.reveal(referent);
                }
            }
            "copy-path" => {
                if let (Some(referent), Some(document)) = (referent, self.document.as_ref()) {
                    let path = path_names(document.dom(), referent);
                    let mut text = String::new();
                    for (index, name) in path.iter().enumerate() {
                        let simple = !name.is_empty()
                            && name.chars().all(|ch| ch.is_ascii_alphanumeric() || ch == '_')
                            && !name.starts_with(|ch: char| ch.is_ascii_digit());
                        if index == 0 {
                            text.push_str(&format!("game:GetService(\"{name}\")"));
                        } else if simple {
                            text.push('.');
                            text.push_str(name);
                        } else {
                            text.push_str(&format!("[\"{}\"]", name.replace('"', "\\\"")));
                        }
                    }
                    if document.kind() == crate::document::Kind::Model {
                        text = path.join(".");
                    }
                    copy(&text);
                    self.snack(tr!("Путь скопирован", "Path copied"));
                }
            }
            "close-editor" => self.close_editor(),
            "tab-open" => {
                if let Some(referent) = referent {
                    self.open_tab(referent);
                }
            }
            "tab-close" => {
                if let Some(referent) = referent {
                    self.close_tab(referent);
                }
            }
            "undo" | "redo" => {
                if let Some(editor) = self.editor.as_mut() {
                    if act == "undo" {
                        editor.undo();
                    } else {
                        editor.redo();
                    }
                }
                self.after_edit();
            }
            "find" => {
                let open = self.editor.as_ref().is_some_and(|editor| editor.find_open);
                if open {
                    self.close_find();
                } else {
                    self.open_find();
                }
            }
            "find-close" => self.close_find(),
            "format" => {
                self.close_overlay();
                self.format_script();
            }
            "problems" => self.show_problems_sheet(),
            "problem-go" => self.go_to_problem(element),
            "bottom-problems" => self.toggle_bottom(Some(crate::desk_ui::Bottom::Problems)),
            "bottom-output" => self.toggle_bottom(Some(crate::desk_ui::Bottom::Output)),
            "bottom-close" => self.toggle_bottom(None),
            "quick-open" => self.quick_open(),
            "pick-color" => {
                if let Some(target) = element.get_attribute("data-key") {
                    self.open_picker(&target);
                }
            }
            "pick-quick" => {
                if let Some(rgb) = element
                    .get_attribute("data-key")
                    .and_then(|key| crate::settings::parse_hex(&key))
                {
                    self.picker_set(rgb, true);
                }
            }
            "pick-ok" => self.picker_ok(),
            "pick-cancel" => self.picker_cancel(),
            "quick-go" => {
                if let Some(referent) = referent {
                    self.quick_go(referent);
                }
            }
            "find-next" | "find-prev" => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.find_step(act == "find-next");
                }
            }
            "find-case" => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.toggle_case();
                }
                self.update_editor_buttons();
            }
            "replace-one" | "replace-all" => {
                let with = dom::input("fr").map(|input| input.value()).unwrap_or_default();
                if let Some(editor) = self.editor.as_mut() {
                    if act == "replace-one" {
                        editor.replace_one(&with);
                    } else {
                        let count = editor.replace_every(&with);
                        self.after_edit();
                        self.snack(&trf!("Заменено: {}", "Replaced: {}",
                            plural(count, "совпадение", "совпадения", "совпадений")
                        ));
                        return;
                    }
                }
                self.after_edit();
            }
            "key" if matches!(
                element.get_attribute("data-key").as_deref(),
                Some("mark" | "all" | "copy")
            ) =>
            {
                let key = element.get_attribute("data-key").unwrap_or_default();
                self.selection_key(&key);
            }
            "key" => {
                let mut typed = false;
                if let Some(editor) = self.editor.as_mut() {
                    if let Some(text) = element.get_attribute("data-insert") {
                        editor.insert(&text);
                        typed = true;
                    } else {
                        match element.get_attribute("data-key").as_deref() {
                            Some("tab") => editor.tab(false),
                            Some("left") => editor.step(false),
                            Some("right") => editor.step(true),
                            _ => {}
                        }
                    }
                }
                self.after_edit();
                if typed {
                    // `.`, `:` and `"` are where suggestions start.
                    self.refresh_completion();
                } else {
                    self.hide_completion();
                }
            }
            "complete" => {
                let index = element
                    .get_attribute("data-i")
                    .and_then(|index| index.parse::<usize>().ok())
                    .unwrap_or(0);
                self.accept_completion(index);
            }
            "dialect-toggle" => {
                self.close_overlay();
                let next = match self.dialect {
                    crate::highlight::Dialect::Luau => crate::highlight::Dialect::Lua55,
                    crate::highlight::Dialect::Lua55 => crate::highlight::Dialect::Luau,
                };
                self.set_dialect(next, true);
                self.snack(&trf!("Язык: {}", "Language: {}", next.label()));
            }
            "complete-toggle" => {
                self.close_overlay();
                self.complete_on = !self.complete_on;
                dom::storage_set("complete", if self.complete_on { "on" } else { "off" });
                if !self.complete_on {
                    self.hide_completion();
                }
                self.snack(if self.complete_on {
                    tr!("Автодополнение включено", "Autocomplete on")
                } else {
                    tr!("Автодополнение выключено", "Autocomplete off")
                });
            }
            "editor-menu" => {
                let size = self.font_size;
                let size_label = format!("{size} px");
                let mut items = vec![
                    Some(("goto", s::FORMAT_LIST_NUMBERED, tr!("Перейти к строке…", "Go to line…"), "")),
                    Some(("select-lines", s::SELECT_ALL, tr!("Выделить строки…", "Select lines…"), "")),
                    Some(("copy-all", s::CONTENT_COPY, tr!("Копировать весь скрипт", "Copy the whole script"), "")),
                    Some(("format", s::FORMAT_ALIGN, tr!("Форматировать", "Format"), "Shift+Alt+F")),
                    Some(("problems", s::ERROR, tr!("Проблемы", "Problems"), "")),
                    Some(("dialect-toggle", s::CODE, tr!("Язык скрипта", "Script language"), self.dialect.label())),
                    None,
                    Some(("font-up", s::TEXT_INCREASE, tr!("Крупнее", "Larger"), &size_label)),
                    Some(("font-down", s::TEXT_DECREASE, tr!("Мельче", "Smaller"), "")),
                    Some((
                        "complete-toggle",
                        s::MATCH_WORD,
                        tr!("Автодополнение", "Autocomplete"),
                        if self.complete_on { tr!("Вкл", "On") } else { tr!("Выкл", "Off") },
                    )),
                    None,
                    Some(("editor-info", s::INFO, tr!("Свойства скрипта", "Script properties"), "")),
                    Some(("editor-reveal", s::ACCOUNT_TREE, tr!("Показать в дереве", "Show in tree"), "")),
                    Some(("revert", s::RESTART, tr!("Отменить все правки", "Revert all edits"), "")),
                    None,
                ];
                if self.cloud_target.is_none() {
                    items.push(Some(("save", s::SAVE, tr!("Сохранить файл", "Save file"), "")));
                }
                items.extend(self.cloud_menu_items());
                self.show_menu(&items);
            }
            "goto" => self.go_to_line_dialog(),
            "select-lines" => self.select_lines_dialog(),
            "select-lines-ok" => self.select_lines(),
            "copy-all" => {
                self.close_overlay();
                self.selection_key("copy-all");
            }
            "goto-ok" => self.go_to_line(),
            "font-up" | "font-down" => {
                self.close_overlay();
                let step = if act == "font-up" { 1.0 } else { -1.0 };
                self.set_font_size(self.font_size + step);
                self.snack(&trf!("Размер кода: {} px", "Code size: {} px", self.font_size));
            }
            "editor-info" => {
                self.close_overlay();
                if let Some(referent) = self.editor.as_ref().map(|editor| editor.referent) {
                    self.open_sheet(referent);
                }
            }
            "editor-reveal" => {
                if let Some(referent) = self.editor.as_ref().map(|editor| editor.referent) {
                    self.reveal(referent);
                }
            }
            "revert" => {
                let edited = match (self.document.as_ref(), self.editor.as_ref()) {
                    (Some(document), Some(editor)) => document.is_edited(editor.referent),
                    _ => false,
                };
                if edited {
                    self.show_dialog(&ui::dialog(
                        Some(s::RESTART),
                        tr!("Отменить все правки?", "Revert all edits?"),
                        tr!("Скрипт вернётся к тексту из файла. Это действие тоже можно отменить кнопкой «Отменить».", "The script returns to the text from the file. This can be undone with “Undo” too."),
                        &[("dismiss", tr!("Нет", "No"), "text"), ("revert-ok", tr!("Отменить правки", "Revert edits"), "text danger")],
                    ));
                } else {
                    self.close_overlay();
                    self.snack(tr!("Скрипт не изменён", "The script is unchanged"));
                }
            }
            "revert-ok" => self.revert_script(),
            _ => {}
        }
    }

    fn show_save_as(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let option = |act: &str, on: bool, label: &str, name: String| {
            format!(
                "<button class=\"opt st\" data-act=\"{act}\"><span class=\"radio{}\"></span><span><div>{label}</div><div class=\"t-body-s muted\">{}</div></span></button>",
                if on { " on" } else { "" },
                ui::esc(&name)
            )
        };
        let body = format!(
            "{}{}",
            option(
                "fmt-binary",
                self.save_as_format == Format::Binary,
                tr!("Бинарный", "Binary"),
                document.suggested_name(Format::Binary)
            ),
            option(
                "fmt-xml",
                self.save_as_format == Format::Xml,
                "XML",
                document.suggested_name(Format::Xml)
            )
        );
        // A model of one script can also go back to a .lua / .luau file.
        let body = if document.file_script().is_some() {
            body + &option(
                "fmt-script",
                self.save_as_format == Format::Script,
                tr!("Скрипт Lua / Luau", "Lua / Luau script"),
                document.suggested_name(Format::Script),
            )
        } else {
            body
        };
        self.show_dialog(&ui::dialog(
            Some(s::SAVE_AS),
            tr!("Сохранить копию", "Save a copy"),
            &body,
            &[
                ("dismiss", tr!("Отмена", "Cancel"), "text"),
                ("save-as-ok", tr!("Сохранить", "Save"), "text"),
            ],
        ));
    }

    fn on_input(&mut self, id: &str) {
        if id == "cp-hex" {
            self.picker_hex();
            return;
        }
        if id.starts_with("set-") {
            self.settings_input(id);
            return;
        }
        if id.starts_with("git-") {
            self.git_input(id);
            return;
        }
        match id {
            "v-title" | "v-notes" => dom::set_hidden("v-error", true),
            "q" => {
                let value = dom::input("q")
                    .map(|input| input.value())
                    .unwrap_or_default();
                dom::set_hidden("clear-q", value.is_empty());
                match self.tab {
                    Tab::Tree => {
                        if let Some(document) = self.document.as_ref() {
                            self.explorer.set_query(document.dom(), &value);
                            if let Some(tree) = dom::html_by_id("tree") {
                                tree.set_scroll_top(0);
                            }
                            self.refresh_tree();
                        }
                    }
                    Tab::Scripts => {
                        self.script_query = value;
                        self.draw_script_list();
                    }
                }
            }
            "ta" => {
                let changed = self.editor.as_mut().is_some_and(Editor::on_input);
                if changed {
                    self.after_edit();
                    self.refresh_completion();
                }
            }
            "oq" => self.quick_query(),
            "iq" => {
                let value = dom::input("iq")
                    .map(|input| input.value())
                    .unwrap_or_default();
                dom::set_html("ilist", &crate::edit_ui::insert_list(&value));
            }
            "mq" => {
                let value = dom::input("mq")
                    .map(|input| input.value())
                    .unwrap_or_default();
                if let (Some(document), Some(referent)) = (self.document.as_ref(), self.move_ref) {
                    dom::set_html(
                        "mlist",
                        &crate::edit_ui::move_list(document, referent, &value),
                    );
                }
            }
            "pc" => self.color_picked(),
            "fq" => {
                let value = dom::input("fq")
                    .map(|input| input.value())
                    .unwrap_or_default();
                if let Some(editor) = self.editor.as_mut() {
                    editor.set_query(&value);
                }
            }
            _ => {}
        }
    }

    fn on_key(&mut self, key: &KeyboardEvent, id: &str) -> bool {
        let name = key.key();
        let ctrl = key.ctrl_key() || key.meta_key();
        if self.picker_open() {
            match name.as_str() {
                "Escape" => self.picker_cancel(),
                "Enter" => self.picker_ok(),
                _ => return false,
            }
            return true;
        }
        if name == "Escape" {
            if self.completion.is_some() {
                self.hide_completion();
                return true;
            }
            if self.desktop && self.screen == Screen::Doc && self.overlay == Overlay::None {
                return self.desk_escape(id);
            }
            return self.back();
        }
        if id == "rn" {
            if name == "Enter" {
                self.commit_rename();
                return true;
            }
            return false;
        }
        if self.desktop && self.screen == Screen::Doc && self.overlay == Overlay::None {
            let lower = name.to_lowercase();
            match (ctrl, lower.as_str()) {
                (true, "w" | "ц") => {
                    if let Some(referent) = self.editor.as_ref().map(|editor| editor.referent) {
                        self.close_tab(referent);
                    }
                    return true;
                }
                (true, "pagedown") => {
                    self.cycle_tab(true);
                    return true;
                }
                (true, "pageup") => {
                    self.cycle_tab(false);
                    return true;
                }
                (true, "tab") => {
                    self.cycle_tab(!key.shift_key());
                    return true;
                }
                (true, " ") if id == "ta" => {
                    // Suggestions on demand, as in an IDE.
                    let complete_on = self.complete_on;
                    self.complete_on = true;
                    self.refresh_completion();
                    self.complete_on = complete_on;
                    return true;
                }
                (false, "f2") if !matches!(id, "ta" | "q" | "fq" | "fr") => {
                    if let Some(selected) = self.selected {
                        self.start_rename(selected);
                    }
                    return true;
                }
                _ => {}
            }
        }
        if ctrl && name.eq_ignore_ascii_case("s") && self.document.is_some() {
            self.save(AfterSave::Nothing);
            return true;
        }
        // Formatting, as in VS Code.
        if key.shift_key() && key.alt_key() && key.code() == "KeyF" && self.editor.is_some() {
            self.format_script();
            return true;
        }
        if ctrl
            && matches!(key.code().as_str(), "KeyP")
            && self.document.is_some()
            && self.screen == Screen::Doc
            && self.overlay == Overlay::None
        {
            self.quick_open();
            return true;
        }
        // Undo and redo of object edits, outside text fields.
        let in_field = matches!(
            id,
            "q" | "iq" | "mq" | "oq" | "tx" | "pn" | "pc" | "ta" | "fq" | "fr" | "rq" | "rn"
        ) || id.starts_with("pf")
            || id.starts_with("set-");
        if ctrl && self.screen == Screen::Doc && !in_field {
            let lower = name.to_lowercase();
            let act = match lower.as_str() {
                "z" if key.shift_key() => Some("doc-redo"),
                "z" => Some("doc-undo"),
                "y" => Some("doc-redo"),
                _ => None,
            };
            if let (Some(act), Some(app)) = (act, dom::by_id("app")) {
                self.act(act, &app);
                return true;
            }
        }
        if ctrl && name.eq_ignore_ascii_case("o") && !in_field {
            pick();
            return true;
        }
        // Desktop shortcuts on the selected object, as in Studio.
        if self.screen == Screen::Doc && !in_field && self.overlay != Overlay::Dialog {
            if let Some(selected) = self.selected {
                let lower = name.to_lowercase();
                let act = match (ctrl, lower.as_str()) {
                    (false, "delete") => Some("del"),
                    (false, "f2") => Some("rename"),
                    (true, "d") => Some("dup"),
                    (true, "c") => Some("copy-inst"),
                    (true, "x") => Some("cut"),
                    (true, "v") if self.clipboard.is_some() => Some("paste"),
                    (true, "i") => Some("ins"),
                    (true, "m") => Some("move"),
                    _ => None,
                };
                if let Some(act) = act {
                    self.act_on(act, selected);
                    return true;
                }
            }
        }
        if id == "oq" && self.quick_key(&name) {
            return true;
        }
        if name == "Enter" && id == "mq" {
            let first = dom::by_id("mlist").and_then(|list| {
                list.query_selector("[data-key]:not([disabled])")
                    .ok()
                    .flatten()
            });
            if let Some(button) = first {
                self.act("move-to", &button);
            }
            return true;
        }
        if name == "Enter" && (matches!(id, "tx" | "pn" | "iq") || id.starts_with("pf")) {
            return self.dialog_enter(id);
        }
        match id {
            "ta" => {
                if self.completion.is_some() {
                    match name.as_str() {
                        "Tab" if !key.shift_key() => {
                            let selected = self
                                .completion
                                .as_ref()
                                .map_or(0, |(_, _, selected)| *selected);
                            self.accept_completion(selected);
                            return true;
                        }
                        // On a computer the plain arrows walk the list
                        // (Alt+arrows on a phone's keyboard).
                        "ArrowDown" | "ArrowUp" if key.alt_key() || self.desktop => {
                            self.move_completion(name == "ArrowDown");
                            return true;
                        }
                        _ => {}
                    }
                }
                let Some(editor) = self.editor.as_mut() else {
                    return false;
                };
                match name.as_str() {
                    "Tab" => editor.tab(key.shift_key()),
                    "z" | "Z" | "я" | "Я" if ctrl => {
                        if key.shift_key() {
                            editor.redo();
                        } else {
                            editor.undo();
                        }
                    }
                    "y" | "Y" | "н" | "Н" if ctrl => {
                        editor.redo();
                    }
                    "f" | "F" | "а" | "А" if ctrl => {
                        self.open_find();
                        return true;
                    }
                    _ => return false,
                }
                self.after_edit();
                true
            }
            "fq" if name == "Enter" => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.find_step(!key.shift_key());
                }
                true
            }
            "cloud-key" if name == "Enter" => {
                if let Some(button) = dom::by_id("app").and_then(|app| {
                    app.query_selector("[data-act=cloud-connect]")
                        .ok()
                        .flatten()
                }) {
                    self.act("cloud-connect", &button);
                }
                true
            }
            "cloud-cookie" if name == "Enter" => {
                self.act_by_name("cloud-connect-cookie");
                true
            }
            "cloud-place" if name == "Enter" => {
                self.add_place();
                true
            }
            "attach-key" if name == "Enter" => {
                self.act_by_name("cloud-key-add-ok");
                true
            }
            "pick-place" if name == "Enter" => {
                self.act_by_name("cloud-pick-id-ok");
                true
            }
            "v-title" if name == "Enter" => {
                if let Some(notes) = dom::textarea("v-notes") {
                    let _ = notes.focus();
                }
                true
            }
            "sel-from" if name == "Enter" => {
                if let Some(to) = dom::input("sel-to") {
                    let _ = to.focus();
                }
                true
            }
            "sel-to" if name == "Enter" => {
                self.select_lines();
                true
            }
            "goto" if name == "Enter" => {
                self.go_to_line();
                true
            }
            "q" if name == "Enter" => {
                if let Some(input) = dom::input("q") {
                    let _ = input.blur();
                }
                true
            }
            _ => false,
        }
    }

    fn on_scroll(&mut self, id: &str) {
        match id {
            "tree" => {
                self.draw_tree();
                if self.renaming.is_some() && dom::by_id("rn").is_none() {
                    // The row scrolled away (and was redrawn without it).
                    self.renaming = None;
                }
                let scrolled = dom::html_by_id("tree").is_some_and(|tree| tree.scroll_top() > 0);
                dom::toggle_class("toolbar", "scrolled", scrolled);
            }
            "suggest" => self.suggest_scrolled = true,
            "slist" => {
                let scrolled = dom::html_by_id("slist").is_some_and(|list| list.scroll_top() > 0);
                dom::toggle_class("toolbar", "scrolled", scrolled);
            }
            "code" => {
                if let Some(editor) = self.editor.as_mut() {
                    editor.view_moved();
                    editor.draw(false);
                }
            }
            _ => {}
        }
    }

    /// Back: close what is on top. `false` when there is nothing left to
    /// close (the host then leaves the app).
    fn back(&mut self) -> bool {
        if self.picker_open() {
            self.picker_cancel();
            return true;
        }
        if self.overlay == Overlay::Dialog {
            self.dismiss();
            return true;
        }
        if self.overlay != Overlay::None {
            self.close_overlay();
            return true;
        }
        match self.screen {
            Screen::Editor => {
                if self.editor.as_ref().is_some_and(|editor| editor.find_open) {
                    self.close_find();
                } else {
                    self.close_editor();
                }
                true
            }
            Screen::Doc => {
                if self.explorer.is_filtered() && self.tab == Tab::Tree {
                    if let Some(document) = self.document.as_ref() {
                        self.explorer.set_query(document.dom(), "");
                        self.explorer.set_scripts_only(document.dom(), false);
                    }
                    self.render_doc();
                } else {
                    self.request_close();
                }
                true
            }
            Screen::Cloud => {
                self.screen = Screen::Home;
                self.render();
                true
            }
            Screen::Settings => {
                self.close_settings();
                true
            }
            Screen::Loading => true,
            Screen::Home => {
                exit();
                false
            }
        }
    }
}

/// Midnight today, local time, in milliseconds.
fn today_start() -> f64 {
    let now = js_sys::Date::new_0();
    js_sys::Date::new_with_year_month_day(
        now.get_full_year(),
        now.get_month() as i32,
        now.get_date() as i32,
    )
    .get_time()
}

/// A time as the lists show it: "Today", "Yesterday" or the date.
fn when_label(time: f64) -> String {
    let today = today_start();
    if time >= today {
        tr!("Сегодня", "Today").to_string()
    } else if time >= today - 86_400_000.0 {
        tr!("Вчера", "Yesterday").to_string()
    } else {
        let date = js_sys::Date::new(&JsValue::from_f64(time));
        format!("{:02}.{:02}", date.get_date(), date.get_month() + 1)
    }
}

/// A time with the hour: "сегодня, 14:05", "12.03, 09:30".
fn when_full(time: f64) -> String {
    let date = js_sys::Date::new(&JsValue::from_f64(time));
    let clock = format!("{:02}:{:02}", date.get_hours(), date.get_minutes());
    let today = today_start();
    if time >= today {
        trf!("сегодня, {clock}", "today, {clock}")
    } else if time >= today - 86_400_000.0 {
        trf!("вчера, {clock}", "yesterday, {clock}")
    } else {
        format!(
            "{:02}.{:02}.{}, {clock}",
            date.get_date(),
            date.get_month() + 1,
            date.get_full_year()
        )
    }
}

/// The host's recents, as JSON: `[{"id", "name", "size", "time"}]`, and
/// for places from the account `"universe"` and `"place"` too.
fn parse_recents(json: &str) -> Vec<Recent> {
    let Ok(value) = js_sys::JSON::parse(json) else {
        return Vec::new();
    };
    let Some(array) = value.dyn_ref::<js_sys::Array>() else {
        return Vec::new();
    };
    let get = |item: &JsValue, key: &str| js_sys::Reflect::get(item, &JsValue::from_str(key)).ok();
    array
        .iter()
        .filter_map(|item| {
            let id = get(&item, "id")?.as_string()?;
            let name = get(&item, "name")?.as_string()?;
            let size = get(&item, "size").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let time = get(&item, "time").and_then(|v| v.as_f64()).unwrap_or(0.0);
            let size = crate::props::human_bytes(size as usize);
            let detail = if crate::local::parse_recent_id(&id).is_some() {
                trf!("Плейс из Roblox · {size}", "Roblox place · {size}")
            } else {
                let format = if name.to_ascii_lowercase().ends_with('x') {
                    "XML"
                } else {
                    tr!("бинарный", "binary")
                };
                let kind = if name.to_ascii_lowercase().contains(".rbxl") {
                    tr!("Место", "Place")
                } else {
                    tr!("Модель", "Model")
                };
                format!("{kind} · {format} · {size}")
            };
            Some(Recent {
                id,
                name,
                detail,
                when: when_label(time),
            })
        })
        .collect()
}
