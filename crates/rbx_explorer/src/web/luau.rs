//! Type checking and formatting, as the page sees it: asking the worker
//! (`web/luau.js`) to check the shown script, drawing what it found
//! (underlines, the Problems panel, the status bar, the phone's chip),
//! and formatting with StyLua. What the checker is told is
//! [`crate::typecheck`]'s.

use std::collections::{HashMap, HashSet, VecDeque};

use rbx_dom::Ref;
use wasm_bindgen::prelude::*;
use web_sys::{Element, MouseEvent};

use super::{dom, with_app, App, Screen};
use crate::complete::api::Api;
use crate::desk_ui::{self, Bottom};
use crate::document::Document;
use crate::highlight::Dialect;
use crate::typecheck::{self, Diag, Known, PlaceTypes};

#[wasm_bindgen]
extern "C" {
    #[wasm_bindgen(js_namespace = rbxHost, js_name = luauStart)]
    fn luau_start();
    #[wasm_bindgen(js_namespace = rbxHost, js_name = luauPlace)]
    fn luau_place(generation: u32, defs: &str);
    #[wasm_bindgen(js_namespace = rbxHost, js_name = luauCheck)]
    fn luau_check(request: &str) -> bool;
    #[wasm_bindgen(js_namespace = rbxHost, js_name = luauStop)]
    fn luau_stop();
    #[wasm_bindgen(js_namespace = rbxHost, js_name = luauFormat)]
    fn luau_format(seq: u32, source: &str, dialect: &str);
    #[wasm_bindgen(js_namespace = rbxHost, js_name = luaCheck)]
    fn lua_check(seq: u32, source: &str);
}

/// Where the language a `.lua` file is read as is remembered (`luau`,
/// `lua55`), once it was switched.
const LUA_FILE_DIALECT: &str = "lua-file-dialect";

/// How long after a key to check a plain Lua script: Lua's parser takes
/// milliseconds, so only long enough not to flag every half-typed word.
const LUA_CHECK_DELAY: i32 = 300;
const LUA_CHECK_DELAY_PHONE: i32 = 600;

/// The language a newly opened document's scripts are read as: a `.lua`
/// file's as last chosen for `.lua` files (Lua 5.5 at first), the rest
/// Luau.
pub(super) fn starting_dialect(document: &Document) -> Dialect {
    match document.default_dialect() {
        Dialect::Lua55 => dom::storage_get(LUA_FILE_DIALECT)
            .and_then(|key| Dialect::from_key(&key))
            .unwrap_or(Dialect::Lua55),
        Dialect::Luau => Dialect::Luau,
    }
}

/// Where the checker is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum Status {
    /// Not loaded yet (it loads with the first script opened).
    Idle,
    Loading,
    Ready,
    Failed(String),
}

/// How long to wait after a key press before checking: a check is real
/// work (the worker runs Luau's analysis), so not after every word, and
/// longer on a phone, which types slower and runs warmer.
const CHECK_DELAY: i32 = 450;
const CHECK_DELAY_PHONE: i32 = 1000;
/// When a worker is started afresh: Luau can't forget a definitions file,
/// so each place-type generation stays in its memory. But starting one
/// reads Roblox's whole API again, seconds of a phone's CPU: only when the
/// old generations add up to something (a small place's types are a few
/// kilobytes), or there are very many.
const GENERATIONS_PER_WORKER: u32 = 12;
const DEFS_BYTES_PER_WORKER: usize = 2 << 20;
const MAX_DEFS_BYTES_PER_WORKER: usize = 16 << 20;
/// How long after typing stops to check at most, however slow checks are.
const CHECK_DELAY_MAX: f64 = 3000.0;
const CHECK_DELAY_MAX_PHONE: f64 = 5000.0;
/// Lines the Output panel keeps.
const LOG_LIMIT: usize = 300;

pub(super) struct Luau {
    /// The setting: check scripts at all.
    pub on: bool,
    pub status: Status,
    known: Option<Known>,
    place: Option<PlaceTypes>,
    /// The document revision the place types were made from.
    place_revision: Option<(u32, u64)>,
    /// Counts opened documents, so a new one gets new place types.
    pub document_serial: u32,
    generation: u32,
    seq: u32,
    /// Checks under way: the script and the text checked.
    pending: HashMap<u32, (Ref, String)>,
    /// When the next check is due (`dom::now_ms`) and whether a timer runs.
    due: f64,
    timer: bool,
    /// The last request sent (a hash), to send nothing new for nothing.
    last_request: Option<u64>,
    /// Place-type generations the running worker has been given, and their
    /// size.
    worker_generations: u32,
    worker_defs_bytes: usize,
    /// The last check sent: its number and when (`dom::now_ms`).
    sent: Option<(u32, f64)>,
    /// How long checks take, smoothed (ms): a long script on a slow phone
    /// can take seconds, and checking again as soon as typing pauses would
    /// keep its CPU busy all the time.
    check_ms: f64,
    /// A check came due while the page was hidden.
    check_when_shown: bool,
    /// What the checker found, per script.
    pub diags: HashMap<Ref, Vec<Diag>>,
    /// The mode of each checked script (`strict`…).
    modes: HashMap<Ref, &'static str>,
    format: Option<(u32, Ref, String)>,
    /// Lua's version, once its parser answered (for the log, once).
    lua_version: Option<String>,
    /// The Output panel's lines.
    pub log: Vec<String>,
    /// The diagnostic the note shows (a point in `#text-area`).
    tip: Option<(usize, usize)>,
}

impl Luau {
    pub fn new() -> Luau {
        Luau {
            on: dom::storage_get("typecheck").as_deref() != Some("off"),
            status: Status::Idle,
            known: None,
            place: None,
            place_revision: None,
            document_serial: 0,
            generation: 0,
            seq: 0,
            pending: HashMap::new(),
            due: 0.0,
            timer: false,
            last_request: None,
            worker_generations: 0,
            worker_defs_bytes: 0,
            sent: None,
            check_ms: 0.0,
            check_when_shown: false,
            diags: HashMap::new(),
            modes: HashMap::new(),
            format: None,
            lua_version: None,
            log: Vec::new(),
            tip: None,
        }
    }
}

/// One wake-up of the check timer.
fn arm_check(delay: i32) {
    dom::timeout(delay, || {
        with_app(|app| app.check_timer_fired());
    });
}

fn clock() -> String {
    let date = js_sys::Date::new_0();
    format!(
        "{:02}:{:02}:{:02}",
        date.get_hours(),
        date.get_minutes(),
        date.get_seconds()
    )
}

// ---- calls from web/luau.js ---------------------------------------------

/// The checker's state: `loading`, `ready` (with what its definitions
/// declare and how long they took), `failed`, `error`, `place`.
#[wasm_bindgen]
pub fn rbx_luau_status(kind: String, info: String) {
    with_app(|app| app.luau_status(&kind, &info));
}

/// What the checker found in check `seq`.
#[wasm_bindgen]
pub fn rbx_luau_result(seq: u32, diagnostics: String) {
    with_app(|app| app.luau_result(seq, &diagnostics));
}

/// Lua 5.5's answer to check `seq`: `ok` (with its version), `error` (with
/// the message), `failed` (it could not be loaded).
#[wasm_bindgen]
pub fn rbx_lua_result(seq: u32, status: String, info: String) {
    with_app(|app| app.lua_result(seq, &status, &info));
}

/// StyLua's answer to format request `seq`: the new text, or the error.
#[wasm_bindgen]
pub fn rbx_formatted(seq: u32, ok: bool, text: String) {
    with_app(|app| app.formatted(seq, ok, &text));
}

impl App {
    /// Adds a line to the Output panel.
    pub(super) fn log(&mut self, line: &str) {
        self.luau.log.push(format!("[{}] {line}", clock()));
        if self.luau.log.len() > LOG_LIMIT {
            let extra = self.luau.log.len() - LOG_LIMIT;
            self.luau.log.drain(..extra);
        }
        if self.bottom == Some(Bottom::Output) {
            self.draw_bottom();
        }
    }

    /// A new document: forget the old one's types and findings.
    pub(super) fn luau_new_document(&mut self) {
        self.luau.document_serial += 1;
        self.luau.place = None;
        self.luau.place_revision = None;
        self.luau.pending.clear();
        self.luau.diags.clear();
        self.luau.modes.clear();
        self.luau.last_request = None;
        self.luau.sent = None;
        self.luau.check_ms = 0.0;
    }

    /// Reads the document's scripts as `dialect` from now on: colours the
    /// shown one again, forgets what the other language's checker found,
    /// and checks again. `chosen`: the user switched (remembered for `.lua`
    /// files).
    pub(super) fn set_dialect(&mut self, dialect: Dialect, chosen: bool) {
        let before = crate::highlight::set_dialect(dialect);
        let changed = before != dialect || self.dialect != dialect;
        self.dialect = dialect;
        if chosen
            && self
                .document
                .as_ref()
                .is_some_and(|document| document.default_dialect() == Dialect::Lua55)
        {
            dom::storage_set(LUA_FILE_DIALECT, dialect.key());
        }
        if !changed {
            return;
        }
        self.luau.pending.clear();
        self.luau.diags.clear();
        self.luau.modes.clear();
        self.luau.last_request = None;
        self.luau.sent = None;
        self.luau.check_ms = 0.0;
        self.luau.tip = None;
        self.hide_completion();
        if let Some(editor) = self.editor.as_mut() {
            editor.set_diags(Vec::new());
            editor.relex();
            self.luau_attach();
        } else {
            self.draw_luau_status();
        }
    }

    /// A script's editor is on screen: show what is known about it, load
    /// the checker if it is not, and check soon.
    pub(super) fn luau_attach(&mut self) {
        let Some(referent) = self.editor.as_ref().map(|editor| editor.referent) else {
            self.draw_luau_status();
            return;
        };
        if let (Some(editor), Some(diags)) = (self.editor.as_mut(), self.luau.diags.get(&referent))
        {
            editor.set_diags(diags.clone());
        }
        self.luau.tip = None;
        self.draw_luau_status();
        if !self.luau.on {
            return;
        }
        if self.dialect == Dialect::Lua55 {
            // Lua's parser loads on the page with the first check; Luau's
            // checker (tens of megabytes) is not needed.
            self.schedule_check(60);
            return;
        }
        if self.luau.status == Status::Idle {
            self.luau.status = Status::Loading;
            self.log(tr!(
                "Загрузка проверки типов Luau…",
                "Loading the Luau type checker…"
            ));
            self.draw_luau_status();
            luau_start();
        }
        self.schedule_check(60);
    }

    /// Checks the shown script `delay` ms from now (later, if one was due
    /// sooner). One timer at a time: typing moves the deadline, and the
    /// timer, when it fires early, waits out the rest.
    pub(super) fn schedule_check(&mut self, delay: i32) {
        if !self.luau.on {
            return;
        }
        self.luau.due = dom::now_ms() + f64::from(delay);
        if !self.luau.timer {
            self.luau.timer = true;
            arm_check(delay);
        }
    }

    fn check_timer_fired(&mut self) {
        let left = self.luau.due - dom::now_ms();
        if left > 4.0 {
            arm_check(left.ceil() as i32);
            return;
        }
        self.luau.timer = false;
        if dom::document().hidden() {
            // Nobody is looking: check when the page is back.
            self.luau.check_when_shown = true;
            return;
        }
        self.run_check();
    }

    /// The page was hidden or shown again (the app went to the background
    /// or came back).
    pub(super) fn luau_visibility(&mut self, hidden: bool) {
        if !hidden && std::mem::take(&mut self.luau.check_when_shown) {
            self.schedule_check(60);
        }
    }

    /// After the shown script's text changed.
    pub(super) fn luau_after_edit(&mut self) {
        if let Some(editor) = self.editor.as_ref() {
            self.luau
                .diags
                .insert(editor.referent, editor.diags.clone());
        }
        self.luau.tip = None;
        dom::set_hidden("dtip", true);
        self.schedule_check(self.check_delay());
        self.draw_luau_status();
    }

    /// How long after a key to check: the base delay, or longer when checks
    /// are slow (a phone then rests between them).
    fn check_delay(&self) -> i32 {
        if self.dialect == Dialect::Lua55 {
            return if self.desktop {
                LUA_CHECK_DELAY
            } else {
                LUA_CHECK_DELAY_PHONE
            };
        }
        let (base, factor, max) = if self.desktop {
            (CHECK_DELAY, 1.0, CHECK_DELAY_MAX)
        } else {
            (CHECK_DELAY_PHONE, 1.5, CHECK_DELAY_MAX_PHONE)
        };
        (self.luau.check_ms * factor).clamp(f64::from(base), max) as i32
    }

    /// Sends the shown script (and the modules it requires) to the checker.
    fn run_check(&mut self) {
        if self.dialect == Dialect::Lua55 {
            self.run_lua_check();
            return;
        }
        if self.luau.status != Status::Ready {
            return;
        }
        let (Some(document), Some(editor), Some(known)) = (
            self.document.as_ref(),
            self.editor.as_ref(),
            self.luau.known.as_ref(),
        ) else {
            return;
        };
        let referent = editor.referent;
        let mode = typecheck::mode_of(&editor.text);
        self.luau.modes.insert(referent, mode);
        if mode == "nocheck" {
            self.luau.diags.insert(referent, Vec::new());
            if let Some(editor) = self.editor.as_mut() {
                editor.set_diags(Vec::new());
            }
            self.draw_luau_status();
            return;
        }
        let dom_ = document.dom();
        let api = Api::shared();
        let key = (self.luau.document_serial, document.revision());
        if self.luau.place_revision != Some(key) || self.luau.place.is_none() {
            // Most edits (a property, a move inside a folder of the same
            // name) leave the types as they were: then the worker, which
            // can't forget definitions, is told nothing.
            let same = self.luau.place.as_ref().and_then(|old| {
                let again = PlaceTypes::build(dom_, old.generation, known, api);
                (again.defs == old.defs).then_some(again)
            });
            match same {
                Some(place) => self.luau.place = Some(place),
                None => {
                    let held = self.luau.worker_defs_bytes;
                    if (self.luau.worker_generations >= GENERATIONS_PER_WORKER
                        && held >= DEFS_BYTES_PER_WORKER)
                        || held >= MAX_DEFS_BYTES_PER_WORKER
                    {
                        self.restart_checker();
                        return;
                    }
                    self.luau.generation += 1;
                    self.luau.worker_generations += 1;
                    let place = PlaceTypes::build(dom_, self.luau.generation, known, api);
                    self.luau.worker_defs_bytes += place.defs.len();
                    luau_place(place.generation, &place.defs);
                    self.luau.place = Some(place);
                    self.luau.last_request = None;
                }
            }
            self.luau.place_revision = Some(key);
        }
        let Some(place) = self.luau.place.as_ref() else {
            return;
        };
        let kind_of = |r: Ref| {
            if dom_.get(r).is_some_and(|i| i.class() == "ModuleScript") {
                "module"
            } else {
                "script"
            }
        };
        let main = typecheck::rewrite(&editor.text, dom_, referent, known);
        let mut modules = Vec::new();
        let mut seen: HashSet<Ref> = HashSet::from([referent]);
        let mut queue: VecDeque<Ref> = main.requires.iter().copied().collect();
        while let Some(module) = queue.pop_front() {
            if !seen.insert(module) || modules.len() >= typecheck::MODULE_LIMIT {
                continue;
            }
            let Some(source) = document.source(module) else {
                continue;
            };
            let rewritten = typecheck::rewrite(&source, dom_, module, known);
            queue.extend(rewritten.requires.iter().copied());
            modules.push(serde_json::json!({
                "name": typecheck::module_name(module),
                "kind": kind_of(module),
                "env": place.env_name(module),
                "envDefs": place.env_defs(module),
                "source": rewritten.source,
            }));
        }
        let mut request = serde_json::json!({
            "name": typecheck::module_name(referent),
            "kind": kind_of(referent),
            "env": place.env_name(referent),
            "envDefs": place.env_defs(referent),
            "source": main.source,
            "modules": modules,
        });
        // The same request as last time (the editor drawn again, a tab
        // shown again): its answer is already on screen or on its way.
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            request.to_string().hash(&mut hasher);
            hasher.finish()
        };
        if self.luau.last_request == Some(hash) {
            return;
        }
        self.luau.seq += 1;
        let seq = self.luau.seq;
        request["seq"] = seq.into();
        if luau_check(&request.to_string()) {
            self.luau.last_request = Some(hash);
            self.luau.sent = Some((seq, dom::now_ms()));
            self.luau
                .pending
                .insert(seq, (referent, editor.text.clone()));
        }
    }

    /// Asks Lua 5.5's parser whether the shown script compiles.
    fn run_lua_check(&mut self) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        let hash = {
            use std::hash::{Hash, Hasher};
            let mut hasher = std::collections::hash_map::DefaultHasher::new();
            ("lua55", editor.referent, &editor.text).hash(&mut hasher);
            hasher.finish()
        };
        if self.luau.last_request == Some(hash) {
            return;
        }
        self.luau.seq += 1;
        let seq = self.luau.seq;
        self.luau.last_request = Some(hash);
        self.luau
            .pending
            .insert(seq, (editor.referent, editor.text.clone()));
        lua_check(seq, &editor.text);
    }

    fn lua_result(&mut self, seq: u32, status: &str, info: &str) {
        let Some((referent, text)) = self.luau.pending.remove(&seq) else {
            return;
        };
        self.luau.pending.retain(|other, _| *other > seq);
        if self.dialect != Dialect::Lua55 {
            return;
        }
        let diags = match status {
            "ok" => {
                if self.luau.lua_version.is_none() {
                    self.luau.lua_version = Some(info.to_string());
                    self.log(&trf!(
                        "Проверка синтаксиса {} готова.",
                        "{} syntax checking ready.",
                        info
                    ));
                }
                Vec::new()
            }
            "error" => typecheck::lua_diag(info, &text).into_iter().collect(),
            _ => {
                self.luau.last_request = None;
                self.log(&trf!(
                    "Проверка синтаксиса Lua недоступна: {}",
                    "Lua syntax checking is unavailable: {}",
                    info
                ));
                return;
            }
        };
        let fresh = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.referent == referent && editor.text == text);
        let shown = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.referent == referent);
        if shown && !fresh {
            self.luau.last_request = None;
            return;
        }
        self.luau.diags.insert(referent, diags.clone());
        if fresh {
            if let Some(editor) = self.editor.as_mut() {
                editor.set_diags(diags);
            }
            self.refresh_tip();
        }
        self.draw_luau_status();
    }

    /// Starts the worker afresh, to free the definitions an old one holds
    /// (see [`GENERATIONS_PER_WORKER`]); it checks again once it is ready.
    fn restart_checker(&mut self) {
        luau_stop();
        self.luau.status = Status::Loading;
        self.luau.place = None;
        self.luau.place_revision = None;
        self.luau.pending.clear();
        self.luau.last_request = None;
        self.luau.worker_generations = 0;
        self.luau.worker_defs_bytes = 0;
        self.luau.sent = None;
        self.log(tr!(
            "Перезапуск проверки типов (освобождение памяти)…",
            "Restarting the type checker (freeing memory)…"
        ));
        self.draw_luau_status();
        luau_start();
    }

    fn luau_status(&mut self, kind: &str, info: &str) {
        match kind {
            "loading" => self.luau.status = Status::Loading,
            "ready" => {
                // What the definitions declare, Luau's version, how long
                // they took, a line each.
                let mut lines = info.splitn(3, '\n');
                let known = lines.next().unwrap_or_default();
                let version = lines.next().unwrap_or_default();
                let ms = lines.next().unwrap_or("0");
                self.luau.known = Some(Known::from_json(known));
                self.luau.status = Status::Ready;
                let seconds = ms.parse::<f64>().unwrap_or(0.0) / 1000.0;
                self.log(&trf!(
                    "Проверка типов Luau {} готова (API Roblox загружен за {:.1} с).",
                    "Luau {} type checker ready (Roblox API read in {:.1} s).",
                    version,
                    seconds
                ));
                self.run_check();
            }
            "failed" => {
                self.luau.status = Status::Failed(info.to_string());
                self.log(&trf!(
                    "Проверка типов недоступна: {}",
                    "Type checking is unavailable: {}",
                    info
                ));
            }
            "error" => {
                self.luau.last_request = None;
                self.log(info);
            }
            _ => {}
        }
        self.draw_luau_status();
    }

    fn luau_result(&mut self, seq: u32, json: &str) {
        if let Some((sent, at)) = self.luau.sent {
            if sent == seq {
                self.luau.sent = None;
                let took = dom::now_ms() - at;
                self.luau.check_ms = if self.luau.check_ms == 0.0 {
                    took
                } else {
                    (self.luau.check_ms + took) / 2.0
                };
            }
        }
        let Some((referent, text)) = self.luau.pending.remove(&seq) else {
            return;
        };
        // Older answers than one already shown are dropped.
        self.luau.pending.retain(|other, _| *other > seq);
        let diags = typecheck::parse_diags(json, self.luau.place.as_ref());
        let fresh = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.referent == referent && editor.text == text);
        let shown = self
            .editor
            .as_ref()
            .is_some_and(|editor| editor.referent == referent);
        if shown && !fresh {
            // Typed since: the next check is due anyway (and may be of
            // this very text again, after an undo: send it then).
            self.luau.last_request = None;
            return;
        }
        self.luau.diags.insert(referent, diags.clone());
        if fresh {
            if let Some(editor) = self.editor.as_mut() {
                editor.set_diags(diags);
            }
            self.refresh_tip();
        }
        self.draw_luau_status();
    }

    /// Counts in the status bar, the activity bar, the phone's chip; the
    /// Problems panel; the checker's state.
    pub(super) fn draw_luau_status(&mut self) {
        let shown = self.editor.as_ref().map(|editor| editor.referent);
        let (errors, warnings) =
            shown
                .and_then(|r| self.luau.diags.get(&r))
                .map_or((0, 0), |diags| {
                    let errors = diags.iter().filter(|d| d.error).count();
                    (errors, diags.len() - errors)
                });
        let total: usize = self.luau.diags.values().map(Vec::len).sum();
        if self.screen == Screen::Editor {
            let chip = (errors + warnings > 0).then(|| desk_ui::status_counts(errors, warnings));
            match chip {
                Some(html) => {
                    dom::set_html_if_changed("ed-diag", &html);
                    dom::set_hidden("ed-diag", false);
                }
                None => dom::set_hidden("ed-diag", true),
            }
            return;
        }
        if !self.desktop || self.screen != Screen::Doc {
            return;
        }
        dom::set_html_if_changed("sb-diag", &desk_ui::status_counts(errors, warnings));
        dom::set_html_if_changed("act-diag", &total.to_string());
        dom::set_hidden("act-diag", total == 0);
        dom::set_html_if_changed(
            "bt-diag",
            &if total > 0 {
                total.to_string()
            } else {
                String::new()
            },
        );
        let state = match &self.luau.status {
            _ if !self.luau.on || self.dialect == Dialect::Lua55 => {
                tr!("Готово", "Ready").to_string()
            }
            Status::Idle | Status::Ready => tr!("Готово", "Ready").to_string(),
            Status::Loading => format!(
                "<span class=\"spin\"></span>{}",
                tr!("Загрузка проверки типов…", "Loading the type checker…")
            ),
            Status::Failed(_) => {
                tr!("Проверка типов недоступна", "Type checking unavailable").to_string()
            }
        };
        dom::set_html_if_changed("sb-state", &state);
        let mode = shown
            .and_then(|r| self.luau.modes.get(&r).copied())
            .or_else(|| {
                self.editor
                    .as_ref()
                    .map(|editor| typecheck::mode_of(&editor.text))
            });
        dom::set_html_if_changed(
            "sb-mode",
            &match (self.dialect, mode, self.luau.on) {
                (Dialect::Lua55, _, _) => "Lua 5.5".to_string(),
                (Dialect::Luau, Some(mode), true) => format!("Luau · {mode}"),
                (Dialect::Luau, _, _) => "Luau".to_string(),
            },
        );
        if self.bottom == Some(Bottom::Problems) {
            self.draw_bottom();
        }
    }

    /// The caret's line and column in the status bar, and the function
    /// it is in in the breadcrumb.
    pub(super) fn draw_caret_status(&mut self) {
        if !self.desktop || self.screen != Screen::Doc {
            return;
        }
        let Some(editor) = self.editor.as_ref() else {
            dom::set_html_if_changed("sb-pos", "");
            return;
        };
        let (line, column) = editor.caret_position();
        dom::set_html_if_changed(
            "sb-pos",
            &trf!("Стр {}, Кол {}", "Ln {}, Col {}", line, column),
        );
        self.draw_crumbs();
    }

    /// The breadcrumb over the code (desktop).
    pub(super) fn draw_crumbs(&mut self) {
        let (Some(document), Some(editor)) = (self.document.as_ref(), self.editor.as_ref()) else {
            dom::set_html_if_changed("crumbs", "");
            dom::set_html_if_changed("cmd-t", tr!("Найти скрипт", "Find a script"));
            return;
        };
        let line = editor.caret_position().0 - 1;
        let scope = crate::textops::enclosing_function(&editor.text, editor.line_starts(), line);
        dom::set_html_if_changed(
            "crumbs",
            &desk_ui::crumbs(document, editor.referent, scope.as_deref()),
        );
        let names = crate::explorer::path_names(document.dom(), editor.referent);
        let short = names
            .iter()
            .rev()
            .take(2)
            .rev()
            .map(|name| crate::ui::esc(name))
            .collect::<Vec<_>>()
            .join(" / ");
        dom::set_html_if_changed("cmd-t", &short);
    }

    /// The panel under the code, as `self.bottom` says.
    pub(super) fn draw_bottom(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        dom::set_hidden("bottom", self.bottom.is_none());
        for (act, on) in [
            ("bottom-problems", self.bottom == Some(Bottom::Problems)),
            ("bottom-output", self.bottom == Some(Bottom::Output)),
        ] {
            if let Some(root) = dom::by_id("desk") {
                if let Ok(Some(tab)) = root.query_selector(&format!(".btab[data-act=\"{act}\"]")) {
                    let _ = tab.class_list().toggle_with_force("on", on);
                }
                if let Ok(Some(button)) =
                    root.query_selector(&format!(".act-btn[data-act=\"{act}\"]"))
                {
                    let _ = button.class_list().toggle_with_force("on", on);
                }
            }
        }
        let html = match self.bottom {
            None => return,
            Some(Bottom::Output) => desk_ui::output_list(&self.luau.log),
            Some(Bottom::Problems) => {
                let mut entries: Vec<(Ref, &[Diag])> = Vec::new();
                let shown = self.editor.as_ref().map(|editor| editor.referent);
                // The shown script first, then the other tabs.
                for referent in shown.into_iter().chain(self.tabs.iter().copied()) {
                    if entries.iter().any(|(r, _)| *r == referent) {
                        continue;
                    }
                    if let Some(diags) = self.luau.diags.get(&referent) {
                        entries.push((referent, diags.as_slice()));
                    }
                }
                desk_ui::problems_list(document, &entries, &self.luau_note())
            }
        };
        dom::set_html_if_changed("bottom-body", &html);
        if self.bottom == Some(Bottom::Output) {
            if let Some(body) = dom::html_by_id("bottom-body") {
                body.set_scroll_top(body.scroll_height());
            }
        }
    }

    /// Why the Problems list may be empty.
    fn luau_note(&self) -> String {
        match &self.luau.status {
            _ if !self.luau.on => tr!(
                "Проверка типов выключена в настройках.",
                "Type checking is off in the settings."
            )
            .to_string(),
            Status::Loading => tr!(
                "Проверка типов загружается…",
                "The type checker is loading…"
            )
            .to_string(),
            Status::Failed(why) => trf!(
                "Проверка типов недоступна: {}",
                "Type checking is unavailable: {}",
                why
            ),
            _ => String::new(),
        }
    }

    /// Opens or switches the bottom panel; the same tab again closes it.
    pub(super) fn toggle_bottom(&mut self, which: Option<Bottom>) {
        self.bottom = if which == self.bottom { None } else { which };
        dom::storage_set("bottom", self.bottom.map_or("", Bottom::key));
        self.draw_bottom();
        if let Some(editor) = self.editor.as_mut() {
            editor.view_moved();
            editor.draw(true);
        }
    }

    /// A problem was clicked: its script, at its place.
    pub(super) fn go_to_problem(&mut self, element: &Element) {
        let Some(referent) = element
            .get_attribute("data-ref")
            .and_then(|value| value.parse::<u32>().ok())
            .map(Ref::new)
        else {
            return;
        };
        let (line, col) = element
            .get_attribute("data-key")
            .and_then(|key| {
                let (line, col) = key.split_once(':')?;
                Some((line.parse::<usize>().ok()?, col.parse::<usize>().ok()?))
            })
            .unwrap_or((0, 0));
        self.close_overlay();
        if self.desktop
            && self.screen == Screen::Doc
            && self.editor.as_ref().map(|editor| editor.referent) != Some(referent)
        {
            self.open_tab(referent);
        }
        if let Some(editor) = self.editor.as_mut() {
            if editor.referent == referent {
                let offset = editor.offset_at(line, col);
                editor.go_to_offset(offset);
                if let Some(textarea) = dom::textarea("ta") {
                    let _ = textarea.focus();
                }
            }
        }
        self.refresh_tip();
    }

    /// The phone's list of problems (the chip in the editor's bar).
    pub(super) fn show_problems_sheet(&mut self) {
        let (Some(document), Some(editor)) = (self.document.as_ref(), self.editor.as_ref()) else {
            return;
        };
        let diags = self
            .luau
            .diags
            .get(&editor.referent)
            .cloned()
            .unwrap_or_default();
        let list =
            desk_ui::problems_list(document, &[(editor.referent, &diags)], &self.luau_note());
        let html = format!(
            "<div class=\"scrim\" data-act=\"dismiss\"></div><div class=\"sheet problems-sheet\" id=\"sheet\" role=\"dialog\"><div class=\"handle\"></div><div class=\"sheet-title\">{}</div><div class=\"body\">{list}</div></div>",
            tr!("Проблемы", "Problems")
        );
        dom::set_html("overlay", &html);
        self.overlay = super::Overlay::Sheet;
    }

    /// The mouse moved over the code: the note of what is under it.
    pub(super) fn editor_hover(&mut self, mouse: &MouseEvent) {
        let Some(editor) = self.editor.as_ref() else {
            return;
        };
        if editor.diags.is_empty() {
            return;
        }
        let on_code = mouse
            .target()
            .and_then(|t| wasm_bindgen::JsCast::dyn_into::<Element>(t).ok())
            .is_some_and(|t| t.id() == "ta");
        let found = on_code
            .then(|| dom::by_id("text-area"))
            .flatten()
            .and_then(|area| {
                let rect = area.get_bounding_client_rect();
                let x = f64::from(mouse.client_x()) - rect.left();
                let y = f64::from(mouse.client_y()) - rect.top();
                editor
                    .diag_at_point(x, y)
                    .map(|(diag, left, top)| (diag.clone(), left, top))
            });
        self.show_tip(found);
    }

    /// The caret moved: the note of what it is on, if anything.
    pub(super) fn refresh_tip(&mut self) {
        let found = self.editor.as_ref().and_then(|editor| {
            let caret = editor.caret()?;
            editor
                .diag_at(caret)
                .map(|(diag, left, top)| (diag.clone(), left, top))
        });
        self.show_tip(found);
    }

    fn show_tip(&mut self, found: Option<(Diag, f64, f64)>) {
        match found {
            Some((diag, left, top)) => {
                let key = (diag.line, diag.col);
                if self.luau.tip == Some(key) {
                    return;
                }
                self.luau.tip = Some(key);
                let message = diag
                    .message
                    .lines()
                    .map(crate::ui::esc)
                    .collect::<Vec<_>>()
                    .join("<br>");
                dom::set_html(
                    "dtip",
                    &format!(
                        "<div class=\"dt-k {}\">{}</div><div class=\"dt-m\">{message}</div>",
                        if diag.error { "e" } else { "w" },
                        crate::ui::esc(&diag.kind_label())
                    ),
                );
                dom::set_style_id("dtip", "left", &format!("{}px", left.max(4.0)));
                dom::set_style_id("dtip", "top", &format!("{}px", top + 2.0));
                dom::set_hidden("dtip", false);
            }
            None => {
                if self.luau.tip.take().is_some() {
                    dom::set_hidden("dtip", true);
                }
            }
        }
    }

    /// The type check setting changed.
    pub(super) fn set_typecheck(&mut self, on: bool) {
        self.luau.on = on;
        dom::storage_set("typecheck", if on { "on" } else { "off" });
        if !on {
            luau_stop();
            self.luau.status = Status::Idle;
            self.luau.known = None;
            self.luau.place = None;
            self.luau.place_revision = None;
            self.luau.pending.clear();
            self.luau.last_request = None;
            self.luau.worker_generations = 0;
            self.luau.diags.clear();
            if let Some(editor) = self.editor.as_mut() {
                editor.set_diags(Vec::new());
            }
        }
    }

    // ---- formatting ------------------------------------------------------

    /// Formats the shown script with StyLua (tabs, as Studio indents).
    pub(super) fn format_script(&mut self) {
        let Some(editor) = self.editor.as_ref() else {
            self.snack(tr!(
                "Откройте скрипт, чтобы его отформатировать",
                "Open a script to format it"
            ));
            return;
        };
        self.luau.seq += 1;
        let seq = self.luau.seq;
        self.luau.format = Some((seq, editor.referent, editor.text.clone()));
        luau_format(seq, &editor.text, self.dialect.key());
    }

    fn formatted(&mut self, seq: u32, ok: bool, text: &str) {
        let Some((expected, referent, before)) = self.luau.format.take() else {
            return;
        };
        if expected != seq {
            return;
        }
        let Some(editor) = self.editor.as_mut() else {
            return;
        };
        if editor.referent != referent || editor.text != before {
            return;
        }
        if !ok {
            let first = text.lines().next().unwrap_or_default().to_string();
            self.log(&trf!("Форматирование: {}", "Formatting: {}", text));
            // Lua 5.5's parser found nothing wrong: what StyLua (which
            // knows Lua up to 5.4) can't read is 5.5's own syntax.
            let valid_lua55 = self.dialect == Dialect::Lua55
                && self
                    .luau
                    .diags
                    .get(&referent)
                    .is_some_and(|diags| diags.is_empty());
            if valid_lua55 {
                self.snack(tr!(
                    "StyLua пока не знает синтаксис Lua 5.5 (объявления global) — этот скрипт не отформатировать",
                    "StyLua doesn't know Lua 5.5 syntax yet (global declarations): this script can't be formatted"
                ));
                return;
            }
            self.snack(&trf!(
                "Не удалось отформатировать — в коде синтаксическая ошибка. {}",
                "Couldn't format: the code has a syntax error. {}",
                first.chars().take(120).collect::<String>()
            ));
            return;
        }
        if text == editor.text {
            self.snack(tr!("Код уже отформатирован", "Already formatted"));
            return;
        }
        // The caret stays on its line (as near as the new text allows).
        let (line, _) = editor.caret_position();
        let starts = crate::textops::line_starts(text);
        let at = starts
            .get(line - 1)
            .copied()
            .unwrap_or(text.len())
            .min(text.len());
        let length = editor.text.len();
        editor.replace(0, length, text, (at, at));
        self.after_edit();
        self.snack(tr!("Скрипт отформатирован", "Script formatted"));
    }
}

impl App {
    /// Ctrl+P: the script finder.
    pub(super) fn quick_open(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        if !self.desktop {
            self.switch_tab(crate::ui::Tab::Scripts);
            if let Some(input) = dom::input("q") {
                let _ = input.focus();
            }
            return;
        }
        dom::set_html("overlay", &desk_ui::quick_open(document, &self.scripts, ""));
        self.overlay = super::Overlay::Sheet;
        if let Some(input) = dom::input("oq") {
            let _ = input.focus();
        }
    }

    /// The finder's query changed.
    pub(super) fn quick_query(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let query = dom::input("oq")
            .map(|input| input.value())
            .unwrap_or_default();
        dom::set_html(
            "olist",
            &desk_ui::quick_list(document, &self.scripts, &query),
        );
    }

    /// Arrow keys and Enter in the finder.
    pub(super) fn quick_key(&mut self, name: &str) -> bool {
        let Some(list) = dom::by_id("olist") else {
            return false;
        };
        let current = list.query_selector(".qo.on").ok().flatten();
        match name {
            "Enter" => {
                if let Some(button) = current {
                    self.act("quick-go", &button);
                }
                true
            }
            "ArrowDown" | "ArrowUp" => {
                let next = current.as_ref().and_then(|button| {
                    if name == "ArrowDown" {
                        button.next_element_sibling()
                    } else {
                        button.previous_element_sibling()
                    }
                });
                if let (Some(current), Some(next)) = (current, next) {
                    let _ = current.class_list().remove_1("on");
                    let _ = next.class_list().add_1("on");
                    if let Ok(next) = wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlElement>(next) {
                        next.scroll_into_view_with_bool(false);
                    }
                }
                true
            }
            _ => false,
        }
    }

    /// A script was picked in the finder.
    pub(super) fn quick_go(&mut self, referent: Ref) {
        self.close_overlay();
        self.open_tab(referent);
        if let Some(textarea) = dom::textarea("ta") {
            let _ = textarea.focus();
        }
    }
}
