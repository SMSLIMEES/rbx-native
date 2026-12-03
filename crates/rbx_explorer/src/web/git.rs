//! GitHub projects on the page (the Windows app): the Source Control
//! panel, creating and cloning projects, and what saving does to a
//! project. The host does the work (see `crate::git`).

use serde_json::{json, Value};
use wasm_bindgen::prelude::*;
use web_sys::Element;

use super::{dom, with_app, App, Overlay, Screen};
use crate::document::{Format, Kind};
use crate::git::{self, GitState, SyncMode};
use crate::icons::symbols as s;
use crate::ui;

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = rbxHost, js_name = gitState)]
    fn git_state() -> String;
    /// A step for the host (see the Windows host's `Host::git`).
    #[wasm_bindgen(js_namespace = rbxHost, js_name = gitCall)]
    fn git_call(cmd: &str, arg: &str);
    /// "create"/"adopt" with the place's bytes.
    #[wasm_bindgen(js_namespace = rbxHost, js_name = gitCreate)]
    fn git_create(bytes: &[u8], options: &str);
}

/// Where the Git panel shows, and what it remembers between draws.
#[derive(Default)]
pub(super) struct GitView {
    pub state: GitState,
    /// The panel replaces the Explorer at the left (desktop).
    pub pane: bool,
    /// The panel is open as a dialog (the phone layout).
    pub dialog: bool,
    /// The clone dialog is open.
    pub clone: bool,
    pub message: String,
    /// A Rojo project made elsewhere: its sourcemap, once read.
    pub sourcemap: Option<Value>,
    /// A commit to make once the save under way is done.
    pub commit_after_save: Option<String>,
    /// The size of the place a create/adopt wrote.
    pub created_len: usize,
    /// The projects folder the create form was last drawn with: a typed
    /// location survives redraws unless the host's folder changes.
    pub shown_root: String,
}

/// The create form's "the project goes to …" line.
fn update_dest() {
    let (Some(location), Some(name)) = (dom::input("git-where"), dom::input("git-name")) else {
        return;
    };
    if let Some(dest) = dom::by_id("git-dest") {
        dest.set_text_content(Some(&git::project_dir(&location.value(), &name.value())));
    }
}

pub(super) fn sync_mode() -> SyncMode {
    SyncMode::from_key(&dom::storage_get("git-sync").unwrap_or_default())
}

// ---- calls from the host ---------------------------------------------------

/// The host's GitHub state changed.
#[wasm_bindgen]
pub fn rbx_git_changed() {
    with_app(|app| {
        app.git.state = git::GitState::parse(&git_state());
        app.git_redraw();
    });
}

/// A line for the Output panel.
#[wasm_bindgen]
pub fn rbx_git_log(line: String) {
    with_app(|app| app.log(&line));
}

/// A sync or commit finished: `line` says how it went.
#[wasm_bindgen]
pub fn rbx_git_done(kind: String, line: String) {
    with_app(|app| {
        if kind == "commit" {
            app.git.message.clear();
            if let Some(input) = dom::textarea("git-msg") {
                input.set_value("");
            }
        }
        app.snack(&line);
    });
}

/// The project's script files (the answer to "read").
#[wasm_bindgen]
pub fn rbx_project_files(json: String) {
    with_app(|app| app.project_files(&json));
}

/// "create"/"adopt" finished: the open place is the project's file now.
#[wasm_bindgen]
pub fn rbx_project_created(name: String) {
    with_app(|app| {
        let length = app.git.created_len;
        if let Some(document) = app.document.as_mut() {
            document.mark_saved(&name, Format::Binary, length);
        }
        app.writable = true;
        app.cloud_target = None;
        app.histories.clear();
        app.git.sourcemap = None;
        if app.screen == super::Screen::Doc {
            app.render_doc();
        }
        app.snack(&trf!(
            "Проект готов: {name} — скрипты на GitHub",
            "The project is ready: {name} — its scripts are on GitHub"
        ));
    });
}

impl App {
    /// Whether the host does GitHub projects.
    pub(super) fn git_available(&self) -> bool {
        self.git.state.available
    }

    pub(super) fn git_init(&mut self) {
        self.git.state = git::GitState::parse(&git_state());
    }

    fn is_place(&self) -> bool {
        self.document
            .as_ref()
            .is_some_and(|d| d.kind() == Kind::Place && d.format() != Format::Script)
    }

    /// Draws whatever shows the Git state.
    pub(super) fn git_redraw(&mut self) {
        match self.screen {
            Screen::Doc if self.desktop && self.git.pane => self.draw_git_pane(),
            Screen::Home if self.overlay == Overlay::None => self.render(),
            Screen::Settings => {
                let token = dom::input("git-token").map(|i| i.value());
                self.render();
                if let (Some(token), Some(input)) = (token, dom::input("git-token")) {
                    input.set_value(&token);
                }
            }
            _ => {}
        }
        if self.git.dialog && self.overlay == Overlay::Dialog {
            self.show_git_dialog();
        } else if self.git.clone && self.overlay == Overlay::Dialog {
            let query = dom::input("git-repo")
                .map(|i| i.value())
                .unwrap_or_default();
            dom::set_html("git-repos", &git::repo_list(&self.git.state, &query));
        }
    }

    fn suggested_project_name(&self) -> String {
        let name = self
            .cloud_target
            .as_ref()
            .map(|t| t.name.clone())
            .or_else(|| self.document.as_ref().map(|d| d.name().to_string()))
            .unwrap_or_default();
        git::suggested_name(&name)
    }

    fn git_panel_html(&mut self) -> String {
        if let Some(input) = dom::textarea("git-msg") {
            self.git.message = input.value();
        }
        let suggested = dom::input("git-name")
            .map(|i| i.value())
            .unwrap_or_else(|| self.suggested_project_name());
        git::panel(
            &self.git.state,
            self.document.is_some(),
            self.is_place(),
            &suggested,
            &self.git.message,
            sync_mode(),
        )
    }

    /// Keeps the form's checkboxes, location and token across a redraw.
    fn keep_inputs(&mut self, draw: impl FnOnce()) {
        let checks: Vec<(&str, Option<bool>)> = ["git-private", "git-rojo", "git-wally"]
            .into_iter()
            .map(|id| (id, dom::input(id).map(|i| i.checked())))
            .collect();
        let token = dom::input("git-token").map(|i| i.value());
        // A typed location, unless the folder itself changed meanwhile
        // (picked with the button or in the settings).
        let location = dom::input("git-where")
            .map(|i| i.value())
            .filter(|_| self.git.state.root == self.git.shown_root);
        draw();
        for (id, on) in checks {
            if let (Some(on), Some(input)) = (on, dom::input(id)) {
                input.set_checked(on);
            }
        }
        if let (Some(token), Some(input)) = (token, dom::input("git-token")) {
            input.set_value(&token);
        }
        if let (Some(location), Some(input)) = (location, dom::input("git-where")) {
            input.set_value(&location);
        }
        self.git.shown_root = self.git.state.root.clone();
        update_dest();
    }

    pub(super) fn draw_git_pane(&mut self) {
        let html = self.git_panel_html();
        self.keep_inputs(|| dom::set_html_if_changed("git-pane", &html));
    }

    fn show_git_dialog(&mut self) {
        let html = self.git_panel_html();
        let dialog = ui::dialog(
            Some(s::FORK),
            tr!("Git и GitHub", "Git and GitHub"),
            &html,
            &[("dismiss", tr!("Закрыть", "Close"), "text")],
        );
        self.keep_inputs(|| dom::set_html("overlay", &dialog));
        self.overlay = Overlay::Dialog;
        self.git.dialog = true;
    }

    /// Opens the Git panel: at the left on a computer, else as a dialog.
    fn open_git(&mut self) {
        if self.screen == Screen::Doc && self.desktop {
            self.close_overlay();
            self.git.pane = true;
            self.remember_scroll();
            self.render_doc();
        } else {
            self.close_overlay();
            self.show_git_dialog();
        }
    }

    /// A document was opened: if it is a project's place, bring in what
    /// its files say.
    pub(super) fn git_opened(&mut self) {
        self.git.sourcemap = None;
        self.git.commit_after_save = None;
        if self.git.state.project.is_some() && self.is_place() {
            git_call("read", "");
        }
    }

    fn project_files(&mut self, json: &str) {
        let Ok(answer) = serde_json::from_str::<Value>(json) else {
            return;
        };
        let rojo_layout = answer.get("layout").and_then(Value::as_str) == Some("rojo");
        self.git.sourcemap = if rojo_layout {
            answer.get("sourcemap").cloned()
        } else {
            None
        };
        let files = git::files_of(&answer);
        let Some(document) = self.document.as_mut() else {
            return;
        };
        let entries = git::entries(document, self.git.sourcemap.as_ref());
        let (changed, added) = git::apply_files(document, &entries, &files, !rojo_layout);
        if changed + added == 0 {
            return;
        }
        self.changed(None);
        self.refresh_dirty();
        self.snack(&trf!(
            "Из файлов проекта: изменено скриптов — {changed}, новых — {added}. Сохраните, чтобы записать в плейс.",
            "From the project's files: {changed} scripts changed, {added} new. Save to put them in the place."
        ));
    }

    /// What a save sends to the project.
    fn sync_options(&self, commit: Option<&str>) -> Option<Value> {
        let project = self.git.state.project.as_ref()?;
        let document = self.document.as_ref()?;
        let entries = git::entries(document, self.git.sourcemap.as_ref());
        let mut payload = git::sync_payload(
            document,
            &entries,
            &project.name,
            project.is_app() && project.rojo,
            project.wally,
        );
        payload["commit"] = json!(commit.unwrap_or_default());
        Some(payload)
    }

    /// The scripts of the open document's edits, for a commit message.
    pub(super) fn edited_summary(&self) -> String {
        let Some(document) = self.document.as_ref() else {
            return String::new();
        };
        let names: Vec<String> = self
            .scripts
            .iter()
            .filter(|r| document.is_edited(**r))
            .filter_map(|r| document.dom().get(*r).map(|i| i.name().to_string()))
            .collect();
        match names.len() {
            0 => tr!("Изменения из RobloxExplorer", "Changes from RobloxExplorer").to_string(),
            1..=3 => trf!("Изменены: {}", "Changed {}", names.join(", ")),
            n => trf!(
                "Изменены: {} и ещё {}",
                "Changed {} and {} more",
                names[..3].join(", "),
                n - 3
            ),
        }
    }

    /// A save to the project's place file finished: write the scripts,
    /// and commit when the panel asked or saving always does.
    /// `summary`: the edited scripts, for an automatic commit's message.
    pub(super) fn git_after_save(&mut self, summary: &str) {
        let pending = self.git.commit_after_save.take();
        if self.git.state.project.is_none() || !self.writable || !self.is_place() {
            return;
        }
        let commit =
            pending.or_else(|| (sync_mode() == SyncMode::Auto).then(|| summary.to_string()));
        if let Some(options) = self.sync_options(commit.as_deref()) {
            git_call("sync", &options.to_string());
        }
    }

    fn require_project_saved(&mut self) -> bool {
        if self.document.as_ref().is_some_and(|d| d.is_dirty()) {
            self.snack(tr!(
                "Сначала сохраните изменения (Ctrl+S)",
                "Save your changes first (Ctrl+S)"
            ));
            return false;
        }
        true
    }

    /// The `git-*` buttons (and `tab-git`).
    pub(super) fn git_act(&mut self, act: &str, element: &Element) {
        let key = element.get_attribute("data-key").unwrap_or_default();
        match act {
            "tab-git" => {
                if self.git.pane && self.desktop {
                    self.git.pane = false;
                    self.render_doc();
                } else {
                    self.open_git();
                }
            }
            "git-settings" => {
                self.close_overlay();
                self.open_settings();
            }
            "git-signin" => git_call("signIn", ""),
            "git-token-ok" => {
                let token = dom::input("git-token")
                    .map(|i| i.value())
                    .unwrap_or_default();
                if token.trim().is_empty() {
                    self.snack(tr!("Вставьте токен", "Paste a token"));
                } else {
                    git_call("signInToken", token.trim());
                }
            }
            "git-token-help" => super::open_url(
                "https://github.com/settings/tokens/new?scopes=repo&description=RobloxExplorer",
            ),
            "git-signout" => git_call("signOut", ""),
            "git-cancel" => git_call("cancel", ""),
            "git-dismiss" => git_call("dismiss", ""),
            "git-root" => git_call("pickRoot", ""),
            "git-where-pick" => {
                let typed = dom::input("git-where")
                    .map(|i| i.value())
                    .unwrap_or_default();
                git_call("pickRoot", typed.trim());
            }
            "git-mode" => {
                dom::storage_set("git-sync", SyncMode::from_key(&key).key());
                self.render();
            }
            "git-create" | "git-adopt" => self.git_create(act == "git-adopt"),
            "git-open-linked" => {
                if let Some(linked) = self.git.state.linked.clone() {
                    self.close_overlay();
                    git_call("open", &linked.dir);
                }
            }
            "git-open-dir" => {
                self.close_overlay();
                git_call("open", &key);
            }
            "git-open-folder" => {
                self.close_overlay();
                git_call("openFolder", "");
            }
            "git-open-repo" => git_call("openRepo", ""),
            "git-folder" => git_call("showFolder", ""),
            "git-refresh" => git_call("refresh", ""),
            "git-pull" => {
                if self.require_project_saved() {
                    git_call("pull", "");
                }
            }
            "git-sync" => {
                if let Some(options) = self.sync_options(None) {
                    git_call("sync", &options.to_string());
                }
            }
            "git-commit" => {
                let typed = dom::textarea("git-msg")
                    .map(|i| i.value())
                    .unwrap_or_default();
                let message = if typed.trim().is_empty() {
                    self.edited_summary()
                } else {
                    typed.trim().to_string()
                };
                if self.document.as_ref().is_some_and(|d| d.is_dirty()) {
                    // The place file too: save, then commit (see `git_after_save`).
                    self.git.commit_after_save = Some(message);
                    self.save(super::AfterSave::Nothing);
                } else if let Some(options) = self.sync_options(Some(&message)) {
                    git_call("sync", &options.to_string());
                }
            }
            "git-serve" => git_call("serve", "on"),
            "git-serve-off" => git_call("serve", "off"),
            "git-wally" => git_call("wally", ""),
            "git-clone" => {
                if self.git.state.github.is_none() {
                    self.close_overlay();
                    self.open_settings();
                    return;
                }
                if self.git.state.repos.is_none() {
                    git_call("repos", "");
                }
                self.close_overlay();
                self.show_dialog(&ui::dialog(
                    Some(s::DOWNLOAD),
                    tr!("Клонировать с GitHub", "Clone from GitHub"),
                    &git::clone_body(&self.git.state, ""),
                    &[
                        ("dismiss", tr!("Отмена", "Cancel"), "text"),
                        ("git-clone-ok", tr!("Клонировать", "Clone"), "text"),
                    ],
                ));
                self.git.clone = true;
                if let Some(input) = dom::input("git-repo") {
                    let _ = input.focus();
                }
            }
            "git-clone-pick" => {
                self.close_overlay();
                git_call("clone", &key);
            }
            "git-clone-ok" => {
                let repo = dom::input("git-repo")
                    .map(|i| i.value())
                    .unwrap_or_default();
                if repo.trim().is_empty() {
                    return;
                }
                self.close_overlay();
                git_call("clone", repo.trim());
            }
            _ => {}
        }
    }

    /// The clone dialog's filter.
    pub(super) fn git_input(&mut self, id: &str) {
        if id == "git-name" || id == "git-where" {
            update_dest();
        } else if id == "git-repo" {
            let query = dom::input("git-repo")
                .map(|i| i.value())
                .unwrap_or_default();
            dom::set_html("git-repos", &git::repo_list(&self.git.state, &query));
        }
    }

    /// "Create the project" (or put this version into the linked one).
    fn git_create(&mut self, adopt: bool) {
        let name = dom::input("git-name")
            .map(|i| i.value())
            .unwrap_or_default();
        let checked = |id: &str, default: bool| dom::input(id).map_or(default, |i| i.checked());
        let private = checked("git-private", true);
        let wally = checked("git-wally", false);
        let (rojo_file, dir) = if adopt {
            let Some(linked) = self.git.state.linked.clone() else {
                return;
            };
            (true, linked.dir)
        } else {
            if name.trim().is_empty() {
                self.snack(tr!("Впишите название проекта", "Type the project's name"));
                return;
            }
            (checked("git-rojo", true), String::new())
        };
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let bytes = match document.encode(Format::Binary) {
            Ok(bytes) => bytes,
            Err(err) => {
                self.snack(&trf!("Не удалось сохранить: {err}", "Couldn't save: {err}"));
                return;
            }
        };
        let entries = git::entries(document, None);
        let project_name = if adopt {
            self.git
                .state
                .linked
                .as_ref()
                .map(|l| l.name.clone())
                .unwrap_or_default()
        } else {
            git::suggested_name(name.trim())
        };
        let mut options = git::sync_payload(document, &entries, &project_name, rojo_file, wally);
        options["mode"] = json!(if adopt { "adopt" } else { "create" });
        options["name"] = json!(name.trim());
        options["private"] = json!(private);
        options["dir"] = json!(dir);
        if !adopt {
            let location = dom::input("git-where")
                .map(|i| i.value())
                .unwrap_or_default();
            options["root"] = json!(location.trim());
        }
        self.git.created_len = bytes.len();
        git_create(&bytes, &options.to_string());
    }
}
