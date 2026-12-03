//! GitHub projects (the Windows app): what the host says about GitHub and
//! the open project, the scripts a save sends to the project folder, the
//! files that come back, and the Source Control panel.
//!
//! The host (`packaging/windows-explorer`, `scm.rs`) does the work —
//! Git, GitHub's API, Rojo, Wally — and keeps its state in `gitState()`:
//!
//! ```json
//! { "available": true, "busy": "", "error": "",
//!   "github": { "login": "octocat", "name": "The Octocat", "source": "gcm" },
//!   "gcm": true, "root": "C:\\Users\\me\\Documents\\Roblox Projects",
//!   "project": { "dir": "…", "name": "Obby", "place": "Obby.rbxl",
//!                "layout": "app", "repo": "octocat/Obby", "url": "…",
//!                "branch": "main", "changes": 2, "ahead": 0, "behind": 1,
//!                "rojo": true, "wally": false, "serving": false, "port": 34872,
//!                "universe": "1", "placeId": "2" },
//!   "linked": { "dir": "…", "name": "Obby", "repo": "octocat/Obby" },
//!   "projects": [ { "dir": "…", "name": "Obby", "repo": "octocat/Obby" } ],
//!   "repos": [ { "full": "octocat/Obby", "private": true, "description": "" } ] }
//! ```

use std::collections::BTreeMap;
use std::fmt::Write;

use rbx_dom::Ref;
use serde_json::{json, Map, Value};

use crate::document::Document;
use crate::icons::{icon, svg, symbols as s};
use crate::rojo::{self, Entry};
use crate::ui::{esc, icon_btn};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitHubUser {
    pub login: String,
    pub name: String,
    /// `gcm` (Git Credential Manager) or `pat` (a pasted token).
    pub source: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectInfo {
    pub dir: String,
    pub name: String,
    pub place: String,
    /// `app` (made by this app: scripts under `src/`) or `rojo` (a Rojo
    /// project made elsewhere).
    pub layout: String,
    pub repo: String,
    pub url: String,
    pub branch: String,
    pub changes: usize,
    pub ahead: usize,
    pub behind: usize,
    pub rojo: bool,
    pub wally: bool,
    pub serving: bool,
    pub port: u16,
    pub universe: String,
    pub place_id: String,
}

impl ProjectInfo {
    pub fn is_app(&self) -> bool {
        self.layout != "rojo"
    }
}

/// A project somewhere on this computer (the open Roblox place's, or a
/// recent one).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProjectRef {
    pub dir: String,
    pub name: String,
    pub repo: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Repo {
    pub full: String,
    pub private: bool,
    pub description: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct GitState {
    /// The host does GitHub projects (only the Windows app).
    pub available: bool,
    /// What a running step is doing; empty when idle.
    pub busy: String,
    pub error: String,
    pub github: Option<GitHubUser>,
    /// Whether Git Credential Manager is installed (browser sign-in);
    /// `None` while unknown.
    pub gcm: Option<bool>,
    pub root: String,
    pub project: Option<ProjectInfo>,
    pub linked: Option<ProjectRef>,
    pub projects: Vec<ProjectRef>,
    /// The user's repositories, once listed.
    pub repos: Option<Vec<Repo>>,
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

fn count(value: &Value, key: &str) -> usize {
    value.get(key).and_then(Value::as_u64).unwrap_or(0) as usize
}

fn project_ref(value: &Value) -> Option<ProjectRef> {
    let dir = text(value, "dir");
    (!dir.is_empty()).then(|| ProjectRef {
        dir,
        name: text(value, "name"),
        repo: text(value, "repo"),
    })
}

impl GitState {
    /// Reads the host's JSON; anything unreadable is "not available".
    pub fn parse(json: &str) -> GitState {
        let Ok(root) = serde_json::from_str::<Value>(json) else {
            return GitState::default();
        };
        if !flag(&root, "available") {
            return GitState::default();
        }
        let github = root
            .get("github")
            .filter(|g| g.is_object())
            .map(|g| GitHubUser {
                login: text(g, "login"),
                name: text(g, "name"),
                source: text(g, "source"),
            })
            .filter(|g| !g.login.is_empty());
        let project = root
            .get("project")
            .filter(|p| p.is_object())
            .map(|p| ProjectInfo {
                dir: text(p, "dir"),
                name: text(p, "name"),
                place: text(p, "place"),
                layout: text(p, "layout"),
                repo: text(p, "repo"),
                url: text(p, "url"),
                branch: text(p, "branch"),
                changes: count(p, "changes"),
                ahead: count(p, "ahead"),
                behind: count(p, "behind"),
                rojo: flag(p, "rojo"),
                wally: flag(p, "wally"),
                serving: flag(p, "serving"),
                port: p.get("port").and_then(Value::as_u64).unwrap_or(34872) as u16,
                universe: text(p, "universe"),
                place_id: text(p, "placeId"),
            })
            .filter(|p| !p.dir.is_empty());
        let repos = root.get("repos").and_then(Value::as_array).map(|list| {
            list.iter()
                .map(|r| Repo {
                    full: text(r, "full"),
                    private: flag(r, "private"),
                    description: text(r, "description"),
                })
                .filter(|r| r.full.contains('/'))
                .collect()
        });
        GitState {
            available: true,
            busy: text(&root, "busy"),
            error: text(&root, "error"),
            github,
            gcm: root.get("gcm").and_then(Value::as_bool),
            root: text(&root, "root"),
            project,
            linked: root.get("linked").and_then(project_ref),
            projects: root
                .get("projects")
                .and_then(Value::as_array)
                .map(|list| list.iter().filter_map(project_ref).collect())
                .unwrap_or_default(),
            repos,
        }
    }
}

// ---- the scripts and the files ------------------------------------------------

/// What a save sends to the project: each script's file (`path → text`)
/// and, for this app's projects, `default.project.json` (empty: none).
pub fn sync_payload(
    document: &Document,
    entries: &[Entry],
    name: &str,
    rojo_file: bool,
    wally: bool,
) -> Value {
    let mut files = Map::new();
    for entry in entries {
        if let Some(source) = document.source(entry.referent) {
            files.insert(entry.path.clone(), Value::String(source));
        }
    }
    let project = if rojo_file {
        rojo::project_file(name, &rojo::plan(document.dom()), wally)
    } else {
        String::new()
    };
    json!({ "files": files, "project": project, "wally": wally })
}

/// Where the scripts of the open project live: this app's layout, or the
/// sourcemap of a Rojo project made elsewhere.
pub fn entries(document: &Document, sourcemap: Option<&Value>) -> Vec<Entry> {
    match sourcemap {
        Some(map) => rojo::sourcemap_entries(document.dom(), map),
        None => rojo::plan(document.dom()).entries,
    }
}

/// Puts what the project's files say into the place: changed scripts get
/// the file's text; with `add`, files with no script yet become scripts
/// (and the folders they are in). Returns how many scripts changed and
/// were added.
pub fn apply_files(
    document: &mut Document,
    entries: &[Entry],
    files: &BTreeMap<String, String>,
    add: bool,
) -> (usize, usize) {
    let found = rojo::overlay(entries, files, |r| document.source(r));
    let mut changed = 0;
    for (referent, text) in &found.changed {
        if document.set_source(*referent, text) {
            changed += 1;
        }
    }
    let mut added = 0;
    if add {
        for (path, text) in &found.added {
            if add_script(document, path, text).is_some() {
                added += 1;
            }
        }
    }
    (changed, added)
}

/// A script from file `path` (under `src/`), in folders made as needed.
fn add_script(document: &mut Document, path: &str, text: &str) -> Option<Ref> {
    let script = rojo::new_script(path)?;
    let mut folders = script.folders.iter();
    let service = folders.next()?;
    let mut parent = rojo::find_stem(document.dom(), document.dom().root_refs(), service)?;
    for folder in folders {
        let children = document.dom().get(parent)?.children().to_vec();
        parent = match rojo::find_stem(document.dom(), &children, folder) {
            Some(found) => found,
            None => {
                let made = document.insert("Folder", Some(parent)).ok()?;
                let _ = document.rename(made, folder);
                made
            }
        };
    }
    let children = document.dom().get(parent)?.children().to_vec();
    let target = match rojo::find_stem(document.dom(), &children, &script.name) {
        Some(found) if document.source(found).is_some() => found,
        Some(_) => return None,
        None => {
            let made = document.insert(script.class, Some(parent)).ok()?;
            let _ = document.rename(made, &script.name);
            made
        }
    };
    document.set_source(target, text);
    Some(target)
}

/// The `files` of the host's `read` answer.
pub fn files_of(answer: &Value) -> BTreeMap<String, String> {
    answer
        .get("files")
        .and_then(Value::as_object)
        .map(|map| {
            map.iter()
                .filter_map(|(k, v)| v.as_str().map(|t| (k.clone(), t.to_string())))
                .collect()
        })
        .unwrap_or_default()
}

/// A repository name for a place called `name` (its file name, or its
/// name on Roblox).
pub fn suggested_name(name: &str) -> String {
    let stem = name
        .rsplit_once('.')
        .filter(|(_, ext)| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "rbxl" | "rbxlx" | "rbxm" | "rbxmx"
            )
        })
        .map_or(name, |(stem, _)| stem);
    rojo::repo_name(stem)
}

// ---- the interface -----------------------------------------------------------

/// How saving treats a project (a setting).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyncMode {
    /// Saving writes the scripts; commits are made from the panel.
    Manual,
    /// Every save also commits and pushes.
    Auto,
}

impl SyncMode {
    pub fn key(self) -> &'static str {
        match self {
            SyncMode::Manual => "manual",
            SyncMode::Auto => "auto",
        }
    }

    pub fn from_key(key: &str) -> SyncMode {
        if key == "auto" {
            SyncMode::Auto
        } else {
            SyncMode::Manual
        }
    }
}

fn button(act: &str, glyph: &str, label: &str, class: &str, disabled: bool) -> String {
    format!(
        "<button class=\"btn {class} has-icon st\" data-act=\"{act}\"{}>{}<span>{}</span></button>",
        if disabled { " disabled" } else { "" },
        svg(glyph, "i"),
        esc(label)
    )
}

fn status_line(state: &GitState) -> String {
    let mut out = String::new();
    if !state.busy.is_empty() {
        let _ = write!(
            out,
            "<div class=\"git-busy\"><svg class=\"spinner sm\" viewBox=\"0 0 48 48\"><circle cx=\"24\" cy=\"24\" r=\"20\"/></svg><span>{}</span><button class=\"btn text st\" data-act=\"git-cancel\">{}</button></div>",
            esc(&state.busy),
            tr!("Отмена", "Cancel")
        );
    }
    if !state.error.is_empty() {
        let _ = write!(
            out,
            "<div class=\"git-error\">{}<span>{}</span>{}</div>",
            icon(s::ERROR),
            esc(&state.error),
            icon_btn("git-dismiss", s::CLOSE, tr!("Скрыть", "Dismiss"), " sm")
        );
    }
    out
}

/// The GitHub sign-in: the browser (Git Credential Manager), or a token.
pub fn sign_in(state: &GitState) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "<div class=\"git-note\">{}</div>",
        tr!(
            "Подключите GitHub один раз — дальше приложение само создаёт репозитории, коммитит и отправляет изменения.",
            "Connect GitHub once — then the app makes repositories, commits and pushes by itself."
        )
    );
    let browser_off = state.gcm == Some(false) || !state.busy.is_empty();
    out.push_str(&button(
        "git-signin",
        s::LOGIN,
        tr!("Войти через браузер", "Sign in with the browser"),
        "filled",
        browser_off,
    ));
    if state.gcm == Some(false) {
        let _ = write!(
            out,
            "<div class=\"git-note\">{}</div>",
            tr!(
                "Вход через браузер работает с Git для Windows (в нём есть Git Credential Manager). Без него — вставьте токен.",
                "The browser sign-in needs Git for Windows (it has Git Credential Manager). Without it, paste a token."
            )
        );
    }
    let _ = write!(
        out,
        "<label class=\"field\"><input id=\"git-token\" type=\"password\" autocomplete=\"off\" spellcheck=\"false\" placeholder=\"ghp_… / github_pat_…\"><span class=\"lbl\">{}</span></label><div class=\"git-row\">{}<button class=\"btn text st\" data-act=\"git-token-help\">{}</button></div>",
        tr!("Или токен GitHub (repo)", "Or a GitHub token (repo)"),
        button("git-token-ok", s::KEY, tr!("Подключить токен", "Use the token"), "tonal", !state.busy.is_empty()),
        tr!("Где взять токен?", "Get a token")
    );
    out
}

/// Where a new project lands: `location\\name` (Windows separators).
pub fn project_dir(location: &str, name: &str) -> String {
    let location = location
        .trim()
        .trim_matches('"')
        .trim_end_matches(['\\', '/']);
    let name = name.trim();
    let name = if name.is_empty() {
        tr!("<название>", "<name>")
    } else {
        name
    };
    if location.is_empty() {
        name.to_string()
    } else {
        format!("{location}\\{name}")
    }
}

/// Inputs for a new project: the name, private, Rojo, Wally, the location.
pub fn create_form(suggested: &str, busy: bool, root: &str) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "<label class=\"field\"><input id=\"git-name\" type=\"text\" autocomplete=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">{}</span></label>",
        esc(suggested),
        tr!("Название проекта и репозитория", "Project and repository name")
    );
    for (id, on, head, sup) in [
        (
            "git-private",
            true,
            tr!("Приватный репозиторий", "Private repository"),
            tr!(
                "Виден только вам и тем, кого вы пригласите",
                "Only you and people you invite see it"
            ),
        ),
        (
            "git-rojo",
            true,
            tr!("Проект Rojo", "Rojo project"),
            tr!(
                "default.project.json — «rojo serve» синхронизирует код со Studio",
                "default.project.json — “rojo serve” syncs the code into Studio"
            ),
        ),
        (
            "git-wally",
            false,
            tr!("Пакеты Wally", "Wally packages"),
            tr!(
                "wally.toml, пакеты в ReplicatedStorage.Packages",
                "wally.toml, packages in ReplicatedStorage.Packages"
            ),
        ),
    ] {
        let _ = write!(
            out,
            "<label class=\"git-check\"><input type=\"checkbox\" id=\"{id}\"{}><span class=\"txt\"><span class=\"head\">{head}</span><span class=\"sup\">{sup}</span></span></label>",
            if on { " checked" } else { "" }
        );
    }
    let _ = write!(
        out,
        "<div class=\"git-where\"><label class=\"field\"><input id=\"git-where\" type=\"text\" autocomplete=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">{}</span></label><button class=\"icon-btn tonal\" data-act=\"git-where-pick\" title=\"{}\" aria-label=\"{}\">{}</button></div>",
        esc(root),
        tr!("Где создать", "Location"),
        tr!("Выбрать папку…", "Pick a folder…"),
        tr!("Выбрать папку…", "Pick a folder…"),
        svg(s::FOLDER_OPEN, "i")
    );
    let _ = write!(
        out,
        "<div class=\"git-note\"><span class=\"git-dest\" id=\"git-dest\">{}</span>{}</div>",
        esc(&project_dir(root, suggested)),
        tr!(
            "Внутри — плейс, скрипты в src/, README. На GitHub уйдёт первый коммит. Выбранная папка запомнится для следующих проектов.",
            "Inside: the place, scripts in src/, a README. The first commit goes to GitHub. The folder is remembered for the next projects."
        )
    );
    out.push_str(&button(
        "git-create",
        s::ADD,
        tr!("Создать проект на GitHub", "Create the project on GitHub"),
        "filled",
        busy,
    ));
    out
}

/// The Source Control panel. `has_doc`: a place is open; `suggested`: a
/// name for a new project; `message`: the commit message typed so far.
pub fn panel(
    state: &GitState,
    has_doc: bool,
    is_place: bool,
    suggested: &str,
    message: &str,
    mode: SyncMode,
) -> String {
    let mut out = String::from("<div class=\"git-pane\">");
    out.push_str(&status_line(state));
    let busy = !state.busy.is_empty();
    let Some(user) = &state.github else {
        let _ = write!(out, "<div class=\"git-h\">GitHub</div>");
        out.push_str(&sign_in(state));
        out.push_str("</div>");
        return out;
    };
    let _ = write!(
        out,
        "<div class=\"git-user\">{}<span class=\"txt\"><span class=\"head\">@{}</span><span class=\"sup\">{}</span></span></div>",
        icon(s::ACCOUNT_CIRCLE),
        esc(&user.login),
        if user.source == "gcm" {
            tr!("GitHub · вход через браузер", "GitHub · browser sign-in")
        } else {
            tr!("GitHub · токен", "GitHub · token")
        }
    );
    match &state.project {
        Some(project) => {
            let _ = write!(
                out,
                "<div class=\"git-h\">{}</div><div class=\"git-proj\"><div class=\"head\">{}</div><div class=\"sup\">{}</div>",
                tr!("Проект", "Project"),
                esc(&project.name),
                esc(&project.dir)
            );
            if !project.repo.is_empty() {
                let _ = write!(
                    out,
                    "<button class=\"git-link st\" data-act=\"git-open-repo\">{}{}</button>",
                    svg(s::OPEN_IN_NEW, "i xs"),
                    esc(&project.repo)
                );
            }
            let mut facts = vec![format!("{} {}", svg(s::FORK, "i xs"), esc(&project.branch))];
            facts.push(if project.changes == 0 {
                tr!("без изменений", "no changes").to_string()
            } else {
                trf!("изменений: {}", "{} changed", project.changes)
            });
            if project.ahead > 0 {
                facts.push(format!("{}{}", svg(s::UPLOAD, "i xs"), project.ahead));
            }
            if project.behind > 0 {
                facts.push(format!("{}{}", svg(s::DOWNLOAD, "i xs"), project.behind));
            }
            let _ = write!(
                out,
                "<div class=\"git-facts\">{}</div></div>",
                facts.join(" · ")
            );
            if project.behind > 0 {
                let _ = write!(
                    out,
                    "<div class=\"git-note warn\">{}</div>",
                    tr!(
                        "На GitHub есть новые коммиты — нажмите «Получить», прежде чем коммитить.",
                        "GitHub has newer commits — press “Pull” before committing."
                    )
                );
            }
            let _ = write!(
                out,
                "<label class=\"field\"><textarea id=\"git-msg\" rows=\"3\" spellcheck=\"false\" placeholder=\"{}\">{}</textarea><span class=\"lbl\">{}</span></label>",
                tr!("Что изменилось", "What changed"),
                esc(message),
                tr!("Сообщение коммита", "Commit message")
            );
            out.push_str("<div class=\"git-row\">");
            out.push_str(&button(
                "git-commit",
                s::COMMIT,
                tr!("Коммит и отправить", "Commit & push"),
                "filled",
                busy || !has_doc,
            ));
            out.push_str("</div><div class=\"git-row\">");
            out.push_str(&button(
                "git-pull",
                s::DOWNLOAD,
                tr!("Получить", "Pull"),
                "outlined",
                busy,
            ));
            out.push_str(&button(
                "git-sync",
                s::SYNC,
                tr!("Записать скрипты", "Write scripts"),
                "outlined",
                busy || !has_doc,
            ));
            out.push_str("</div>");
            let _ = write!(
                out,
                "<div class=\"git-note\">{}</div>",
                match mode {
                    SyncMode::Manual => tr!(
                        "Сохранение (Ctrl+S) записывает скрипты в папку проекта; коммит — отсюда. Режим меняется в настройках.",
                        "Saving (Ctrl+S) writes the scripts to the project folder; commit from here. Change the mode in Settings."
                    ),
                    SyncMode::Auto => tr!(
                        "Каждое сохранение (Ctrl+S) само делает коммит и отправляет его на GitHub. Режим меняется в настройках.",
                        "Every save (Ctrl+S) commits and pushes to GitHub by itself. Change the mode in Settings."
                    ),
                }
            );
            if project.rojo || !project.is_app() {
                let _ = write!(
                    out,
                    "<div class=\"git-h\">Rojo</div><div class=\"git-row\">"
                );
                if project.serving {
                    out.push_str(&button(
                        "git-serve-off",
                        s::STOP,
                        tr!("Остановить rojo serve", "Stop rojo serve"),
                        "tonal",
                        false,
                    ));
                    let _ = write!(out, "</div><div class=\"git-note\">{}</div>", trf!(
                        "В Studio: плагин Rojo → Connect, localhost:{}. Код из src/ синхронизируется в открытый плейс.",
                        "In Studio: the Rojo plugin → Connect, localhost:{}. The code in src/ syncs into the open place.",
                        project.port
                    ));
                } else {
                    out.push_str(&button(
                        "git-serve",
                        s::PLAY,
                        tr!("rojo serve", "rojo serve"),
                        "outlined",
                        busy,
                    ));
                    out.push_str("</div>");
                }
            }
            if project.wally {
                let _ = write!(
                    out,
                    "<div class=\"git-h\">Wally</div><div class=\"git-row\">"
                );
                out.push_str(&button(
                    "git-wally",
                    s::PACKAGE,
                    tr!("wally install", "wally install"),
                    "outlined",
                    busy,
                ));
                out.push_str("</div>");
            }
            out.push_str("<div class=\"git-row\">");
            out.push_str(&button(
                "git-folder",
                s::FOLDER_OPEN,
                tr!("Папка", "Folder"),
                "text",
                false,
            ));
            out.push_str(&button(
                "git-refresh",
                s::REFRESH,
                tr!("Обновить", "Refresh"),
                "text",
                busy,
            ));
            out.push_str("</div>");
        }
        None if has_doc && is_place => {
            if let Some(linked) = &state.linked {
                let _ = write!(
                    out,
                    "<div class=\"git-h\">{}</div><div class=\"git-proj\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></div><div class=\"git-note\">{}</div><div class=\"git-row\">{}</div><div class=\"git-row\">{}</div>",
                    tr!("Этот плейс уже в проекте", "This place already has a project"),
                    esc(&linked.name),
                    esc(&linked.dir),
                    tr!(
                        "Откройте проект — или запишите в него версию из Roblox (скрипты и плейс) отдельным коммитом.",
                        "Open the project — or put the Roblox version (scripts and place) into it as a commit."
                    ),
                    button("git-open-linked", s::FOLDER_OPEN, tr!("Открыть проект", "Open the project"), "filled", busy),
                    button("git-adopt", s::CLOUD_DOWNLOAD, tr!("Записать версию из Roblox", "Put the Roblox version in"), "outlined", busy)
                );
            } else {
                let _ = write!(
                    out,
                    "<div class=\"git-h\">{}</div><div class=\"git-note\">{}</div>",
                    tr!("Подключить к GitHub", "Connect to GitHub"),
                    tr!(
                        "Приложение создаст папку на компьютере и репозиторий на GitHub, разложит скрипты по файлам и отправит первый коммит.",
                        "The app makes a folder on this computer and a repository on GitHub, puts each script in a file and pushes the first commit."
                    )
                );
                out.push_str(&create_form(suggested, busy, &state.root));
            }
        }
        None => {
            let _ = write!(
                out,
                "<div class=\"git-note\">{}</div>",
                if has_doc {
                    tr!(
                        "Проектом GitHub может стать плейс (.rbxl/.rbxlx).",
                        "A place (.rbxl/.rbxlx) can become a GitHub project."
                    )
                } else {
                    tr!("Откройте плейс или проект.", "Open a place or a project.")
                }
            );
        }
    }
    let _ = write!(
        out,
        "<div class=\"git-h\">{}</div><div class=\"git-row\">",
        tr!("Другие проекты", "Other projects")
    );
    out.push_str(&button(
        "git-clone",
        s::DOWNLOAD,
        tr!("Клонировать…", "Clone…"),
        "text",
        busy,
    ));
    out.push_str(&button(
        "git-open-folder",
        s::FOLDER_OPEN,
        tr!("Открыть папку…", "Open folder…"),
        "text",
        busy,
    ));
    out.push_str("</div></div>");
    out
}

/// The home screen's way to GitHub projects (Windows).
pub fn home_card(state: &GitState) -> String {
    let mut out =
        String::from("<div class=\"section-title\">GitHub</div><div class=\"list card\">");
    let sup = match &state.github {
        Some(user) => trf!(
            "@{} · клонировать или открыть проект",
            "@{} · clone or open a project",
            esc(&user.login)
        ),
        None => tr!(
            "Подключите аккаунт: проекты Rojo, Wally и коммиты прямо из приложения",
            "Connect an account: Rojo, Wally projects and commits right from the app"
        )
        .to_string(),
    };
    let _ = write!(
        out,
        "<button class=\"li two st\" data-act=\"{}\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{sup}</div></span><span class=\"trail\">{}</span></button>",
        if state.github.is_some() { "git-clone" } else { "git-settings" },
        icon(s::FORK),
        if state.github.is_some() {
            tr!("Клонировать с GitHub", "Clone from GitHub")
        } else {
            tr!("Подключить GitHub", "Connect GitHub")
        },
        icon(s::CHEVRON_RIGHT)
    );
    let _ = write!(
        out,
        "<button class=\"li st\" data-act=\"git-open-folder\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div></span></button>",
        icon(s::FOLDER_OPEN),
        tr!("Открыть папку проекта…", "Open a project folder…")
    );
    for project in state.projects.iter().take(5) {
        let _ = write!(
            out,
            "<button class=\"li two st\" data-act=\"git-open-dir\" data-key=\"{}\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span></button>",
            esc(&project.dir),
            icon(s::FOLDER),
            esc(&project.name),
            esc(if project.repo.is_empty() { &project.dir } else { &project.repo })
        );
    }
    out.push_str("</div>");
    out
}

/// "Clone": the user's repositories, or one typed in.
pub fn clone_body(state: &GitState, query: &str) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "<label class=\"field\"><input id=\"git-repo\" type=\"text\" autocomplete=\"off\" spellcheck=\"false\" placeholder=\"owner/name\" value=\"{}\"><span class=\"lbl\">{}</span></label>",
        esc(query),
        tr!("Репозиторий или ссылка", "Repository or link")
    );
    out.push_str("<div class=\"git-repos\" id=\"git-repos\">");
    out.push_str(&repo_list(state, query));
    out.push_str("</div>");
    out
}

pub fn repo_list(state: &GitState, query: &str) -> String {
    let mut out = String::new();
    let Some(repos) = &state.repos else {
        let _ = write!(
            out,
            "<div class=\"git-note\">{}</div>",
            if state.busy.is_empty() {
                tr!(
                    "Список репозиториев не загружен.",
                    "The repositories aren't listed."
                )
            } else {
                tr!("Загружаю…", "Loading…")
            }
        );
        return out;
    };
    let wanted = query.trim().to_lowercase();
    let mut shown = 0;
    for repo in repos
        .iter()
        .filter(|r| wanted.is_empty() || r.full.to_lowercase().contains(&wanted))
        .take(60)
    {
        shown += 1;
        let _ = write!(
            out,
            "<button class=\"li two st\" data-act=\"git-clone-pick\" data-key=\"{}\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span></button>",
            esc(&repo.full),
            icon(if repo.private { s::C_LOCK } else { s::FORK }),
            esc(&repo.full),
            esc(if repo.description.is_empty() {
                if repo.private { tr!("приватный", "private") } else { tr!("публичный", "public") }
            } else {
                &repo.description
            })
        );
    }
    if shown == 0 {
        let _ = write!(
            out,
            "<div class=\"git-note\">{}</div>",
            tr!("Ничего не нашлось.", "Nothing found.")
        );
    }
    out
}

/// Settings → GitHub (Windows).
pub fn settings_section(state: &GitState, mode: SyncMode) -> String {
    let mut out = String::new();
    let _ = write!(
        out,
        "<div class=\"section-title\">{}GitHub</div><div class=\"list card git-settings\">",
        icon(s::FORK)
    );
    match &state.github {
        Some(user) => {
            let _ = write!(
                out,
                "<div class=\"li two\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">@{}</div><div class=\"sup\">{}</div></span><button class=\"btn text st\" data-act=\"git-signout\">{}</button></div>",
                icon(s::ACCOUNT_CIRCLE),
                esc(&user.login),
                esc(if user.name.is_empty() { &user.login } else { &user.name }),
                tr!("Выйти", "Sign out")
            );
        }
        None => {
            let _ = write!(
                out,
                "<div class=\"git-pad\">{}{}</div>",
                status_line(state),
                sign_in(state)
            );
        }
    }
    let _ = write!(
        out,
        "<button class=\"li two st\" data-act=\"git-root\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span></button>",
        icon(s::FOLDER_OPEN),
        tr!("Папка для проектов", "Projects folder"),
        esc(&state.root)
    );
    for (key, head, sup) in [
        (
            SyncMode::Manual,
            tr!("Сохранение записывает скрипты", "Saving writes the scripts"),
            tr!(
                "Коммит и отправка — кнопкой в панели Git, как в VS Code",
                "Commit and push with the Git panel's button, as in VS Code"
            ),
        ),
        (
            SyncMode::Auto,
            tr!(
                "Каждое сохранение — коммит и отправка",
                "Every save commits and pushes"
            ),
            tr!(
                "Сохранили — и изменения сразу на GitHub",
                "Save, and the changes are on GitHub"
            ),
        ),
    ] {
        let on = mode == key;
        let _ = write!(
            out,
            "<button class=\"li two st opt{}\" data-act=\"git-mode\" data-key=\"{}\"><span class=\"radio{}\"></span><span class=\"txt\"><div class=\"head\">{head}</div><div class=\"sup\">{sup}</div></span></button>",
            if on { " on" } else { "" },
            key.key(),
            if on { " on" } else { "" }
        );
    }
    out.push_str("</div>");
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn joins_the_project_folder() {
        assert_eq!(project_dir(r"D:\Games\", "Obby"), r"D:\Games\Obby");
        assert_eq!(
            project_dir(r#" "C:\My Stuff" "#, " Obby "),
            r"C:\My Stuff\Obby"
        );
        assert_eq!(project_dir("C:/x/", "A"), r"C:/x\A");
        assert_eq!(project_dir("", "A"), "A");
    }

    #[test]
    fn reads_the_host_state() {
        let state = GitState::parse(
            r#"{"available":true,"busy":"","error":"","github":{"login":"octo","name":"O","source":"gcm"},
                "gcm":true,"root":"C:\\P","project":{"dir":"C:\\P\\Obby","name":"Obby","place":"Obby.rbxl",
                "layout":"app","repo":"octo/Obby","branch":"main","changes":2,"ahead":1,"behind":0,
                "rojo":true,"wally":false,"serving":false,"port":34872},
                "linked":null,"projects":[{"dir":"C:\\P\\Obby","name":"Obby","repo":"octo/Obby"}],
                "repos":[{"full":"octo/Obby","private":true,"description":null}]}"#,
        );
        assert!(state.available);
        assert_eq!(state.github.as_ref().unwrap().login, "octo");
        let project = state.project.as_ref().unwrap();
        assert_eq!((project.changes, project.ahead), (2, 1));
        assert!(project.is_app() && project.rojo);
        assert_eq!(state.projects.len(), 1);
        assert_eq!(state.repos.as_ref().unwrap()[0].description, "");
        assert!(!GitState::parse("{}").available);
        assert!(!GitState::parse("nonsense").available);
    }

    #[test]
    fn files_come_back_into_the_place() {
        use rbx_dom::{Variant, WeakDom};
        let mut dom = WeakDom::new();
        let sss = dom.new_instance("ServerScriptService", "ServerScriptService", None);
        let main = dom.new_instance("Script", "Main", Some(sss));
        let _ = dom.set_property(main, "Source", Variant::String("print(1)".into()));
        let bytes = rbx_binary::serialize(&dom).unwrap();
        let mut document = Document::open("Game.rbxl", &bytes).unwrap();
        let found = entries(&document, None);
        assert_eq!(found.len(), 1);
        let payload = sync_payload(&document, &found, "Game", true, false);
        assert_eq!(
            payload["files"]["src/ServerScriptService/Main.server.luau"],
            "print(1)"
        );
        assert!(payload["project"]
            .as_str()
            .unwrap()
            .contains("Main.server.luau"));
        let mut files = BTreeMap::new();
        files.insert(
            "src/ServerScriptService/Main.server.luau".to_string(),
            "print(2)\r\n".to_string(),
        );
        files.insert(
            "src/ServerScriptService/Tools/Thing.luau".to_string(),
            "return 3".to_string(),
        );
        files.insert(
            "src/NoSuchService/X.luau".to_string(),
            "return 4".to_string(),
        );
        assert_eq!(apply_files(&mut document, &found, &files, true), (1, 1));
        let again = entries(&document, None);
        let paths: Vec<&str> = again.iter().map(|e| e.path.as_str()).collect();
        assert_eq!(
            paths,
            [
                "src/ServerScriptService/Main.server.luau",
                "src/ServerScriptService/Tools/Thing.luau"
            ]
        );
        assert_eq!(
            document.source(again[0].referent).as_deref(),
            Some("print(2)\n")
        );
        assert_eq!(
            document.source(again[1].referent).as_deref(),
            Some("return 3")
        );
        // Nothing new the second time.
        assert_eq!(apply_files(&mut document, &again, &files, true), (0, 0));
    }

    #[test]
    fn suggests_repository_names() {
        assert_eq!(suggested_name("My Obby.rbxl"), "My-Obby");
        assert_eq!(suggested_name("Игра"), "Igra");
        assert_eq!(suggested_name("!!!"), "roblox-place");
    }

    #[test]
    fn panel_offers_what_fits() {
        let mut state = GitState {
            available: true,
            ..GitState::default()
        };
        assert!(panel(&state, true, true, "x", "", SyncMode::Manual).contains("git-signin"));
        state.github = Some(GitHubUser {
            login: "octo".into(),
            ..GitHubUser::default()
        });
        let html = panel(&state, true, true, "Obby", "", SyncMode::Manual);
        assert!(html.contains("git-create") && html.contains("value=\"Obby\""));
        state.project = Some(ProjectInfo {
            dir: "d".into(),
            rojo: true,
            ..ProjectInfo::default()
        });
        let html = panel(&state, true, true, "Obby", "fix", SyncMode::Auto);
        assert!(
            html.contains("git-commit")
                && html.contains("git-serve")
                && html.contains(">fix</textarea>")
        );
    }
}
