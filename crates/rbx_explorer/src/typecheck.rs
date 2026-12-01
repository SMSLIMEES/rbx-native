//! Luau type checking: what the editor hands Luau's own type checker (it
//! runs in a Web Worker, see `web/luau.js`) and how its answers come back.
//!
//! The checker knows Roblox's API from luau-lsp's definitions; this module
//! adds what only the open place knows, the way luau-lsp does with a
//! Rojo sourcemap:
//!
//!  - every object becomes a type of its own that extends its class with
//!    its children (`workspace.Baseplate`, `script.Parent.Config` and
//!    `game.ReplicatedStorage.Remotes.Hit` are typed, a typo is an error);
//!  - each script gets `game`, `workspace` and `script` of those types;
//!  - `require(script.Parent.Module)` and friends are pointed at the
//!    module itself, so its return type flows into the script;
//!  - `Instance.new("Part")` and `game:GetService("Players")` get their
//!    exact type (luau-lsp has built-in rules for these; this checker
//!    does not, so the text it checks says it in a way it understands).
//!
//! The rewrites keep every line and column where it was: diagnostics point
//! at the user's text unchanged.

use std::collections::{HashMap, HashSet};
use std::fmt::Write;

use rbx_dom::{Ref, WeakDom};

use crate::complete::api::Api;

/// More objects than this and the rest are left to their class's type.
pub const PLACE_LIMIT: usize = 25_000;

/// At most this many modules come along with a script (the ones it
/// requires, and theirs).
pub const MODULE_LIMIT: usize = 40;

/// What the checker's definitions declare, as it reports once loaded.
#[derive(Clone, Debug, Default)]
pub struct Known {
    pub classes: HashSet<String>,
    pub services: Vec<String>,
    pub creatable: HashSet<String>,
}

impl Known {
    /// Reads `{"classes":[…],"services":[…],"creatable":[…]}`.
    pub fn from_json(text: &str) -> Known {
        let value: serde_json::Value = serde_json::from_str(text).unwrap_or_default();
        let list = |key: &str| -> Vec<String> {
            value[key]
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default()
        };
        Known {
            classes: list("classes").into_iter().collect(),
            services: list("services"),
            creatable: list("creatable").into_iter().collect(),
        }
    }

    /// `class`, or its nearest ancestor the definitions declare.
    pub fn declared<'a>(&self, class: &'a str, api: &'a Api) -> &'a str {
        let mut current = Some(class);
        let mut guard = 0;
        while let Some(name) = current {
            if self.classes.contains(name) {
                return name;
            }
            current = api
                .class(name)
                .and_then(|descriptor| descriptor.superclass.as_deref());
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        "Instance"
    }
}

/// The open place as types (see the module docs).
#[derive(Debug, Default)]
pub struct PlaceTypes {
    pub generation: u32,
    /// The definitions file: one `declare extern type` per object.
    pub defs: String,
    index: HashMap<Ref, usize>,
    /// The declared class behind each object's type.
    classes: Vec<String>,
    /// The type of the place's Workspace.
    workspace: String,
}

fn is_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some(c) if c.is_ascii_alphabetic() || c == '_')
        && chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

const RESERVED: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "if", "in", "local",
    "nil", "not", "or", "repeat", "return", "then", "true", "until", "while", "continue", "type",
    "export", "typeof", "declare", "extern", "with", "self",
];

/// `name` as a key of a type: `Name` or `["Odd name"]`; `None` for names
/// no key can spell.
fn key(name: &str) -> Option<String> {
    if name.is_empty() || name.chars().any(char::is_control) {
        return None;
    }
    if is_identifier(name) && !RESERVED.contains(&name) {
        return Some(name.to_string());
    }
    let mut out = String::from("[\"");
    for c in name.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            _ => out.push(c),
        }
    }
    out.push_str("\"]");
    Some(out)
}

impl PlaceTypes {
    pub fn build(dom: &WeakDom, generation: u32, known: &Known, api: &Api) -> PlaceTypes {
        let mut place = PlaceTypes {
            generation,
            ..PlaceTypes::default()
        };
        // Number the objects breadth first, so a huge place keeps its
        // upper levels typed.
        let mut order: Vec<Ref> = Vec::new();
        let mut queue: std::collections::VecDeque<Ref> = dom.root_refs().iter().copied().collect();
        while let Some(referent) = queue.pop_front() {
            if order.len() >= PLACE_LIMIT {
                break;
            }
            let Some(instance) = dom.get(referent) else {
                continue;
            };
            place.index.insert(referent, order.len());
            place
                .classes
                .push(known.declared(instance.class(), api).to_string());
            order.push(referent);
            queue.extend(instance.children().iter().copied());
        }
        let game = place.game_type();
        let mut out = String::with_capacity(order.len() * 64);
        let _ = writeln!(out, "declare extern type {game} extends DataModel with");
        place.write_children(&mut out, dom, dom.root_refs(), "DataModel", api);
        out.push_str("end\n");
        for (index, referent) in order.iter().enumerate() {
            let Some(instance) = dom.get(*referent) else {
                continue;
            };
            let class = place.classes[index].as_str();
            let _ = writeln!(
                out,
                "declare extern type {} extends {class} with",
                place.type_at(index)
            );
            let parent = match dom.parent(*referent) {
                Some(parent) => place.type_of(parent),
                None => Some(game.clone()),
            };
            if let Some(parent) = parent {
                let _ = writeln!(out, "\tParent: {parent}");
            }
            place.write_children(&mut out, dom, instance.children(), class, api);
            out.push_str("end\n");
        }
        // `game:GetService("X")`, rewritten to `_S.X(0)` (see [`rewrite`]).
        let _ = writeln!(out, "export type {} = {{", place.services_type());
        let mut seen = HashSet::new();
        for service in &known.services {
            if !seen.insert(service.as_str()) {
                continue;
            }
            let ty = dom
                .root_refs()
                .iter()
                .find(|root| dom.get(**root).is_some_and(|i| i.class() == service))
                .and_then(|root| place.type_of(*root))
                .unwrap_or_else(|| service.clone());
            let _ = writeln!(out, "\t{service}: (number) -> {ty},");
        }
        out.push_str("}\n");
        place.workspace = dom
            .root_refs()
            .iter()
            .find(|root| dom.get(**root).is_some_and(|i| i.class() == "Workspace"))
            .and_then(|root| place.type_of(*root))
            .unwrap_or_else(|| "Workspace".to_string());
        place.defs = out;
        place
    }

    fn write_children(
        &self,
        out: &mut String,
        dom: &WeakDom,
        children: &[Ref],
        class: &str,
        api: &Api,
    ) {
        let mut names = HashSet::new();
        for child in children {
            let (Some(instance), Some(ty)) = (dom.get(*child), self.type_of(*child)) else {
                continue;
            };
            let name = instance.name();
            // A property or method of the same name wins in Roblox too.
            if name == "Parent" || api.member(class, name).is_some() || !names.insert(name) {
                continue;
            }
            if let Some(key) = key(name) {
                let _ = writeln!(out, "\t{key}: {ty}");
            }
        }
    }

    fn type_at(&self, index: usize) -> String {
        format!("P{}_{index}", self.generation)
    }

    pub fn game_type(&self) -> String {
        format!("P{}_G", self.generation)
    }

    pub fn services_type(&self) -> String {
        format!("P{}__S", self.generation)
    }

    /// The type of an object, if it got one.
    pub fn type_of(&self, referent: Ref) -> Option<String> {
        self.index.get(&referent).map(|index| self.type_at(*index))
    }

    /// The globals of one script: its own place-aware `script`, `game`,
    /// `workspace`, and the `_S` that `GetService` calls are rewritten to.
    pub fn env_defs(&self, script: Ref) -> String {
        format!(
            "declare game: {}\ndeclare workspace: {}\ndeclare script: {}\ndeclare _S: {}\n",
            self.game_type(),
            self.workspace,
            self.type_of(script)
                .unwrap_or_else(|| "LuaSourceContainer".to_string()),
            self.services_type()
        )
    }

    /// The environment name for a script's globals.
    pub fn env_name(&self, script: Ref) -> String {
        format!("e{}_{}", self.generation, script.value())
    }

    /// A message as the user should read it: the place's type names
    /// (`P3_17`) become the classes they stand for.
    pub fn clean_message(&self, message: &str) -> String {
        let mut out = String::with_capacity(message.len());
        let bytes = message.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            let boundary =
                at == 0 || !(bytes[at - 1].is_ascii_alphanumeric() || bytes[at - 1] == b'_');
            if boundary && bytes[at] == b'P' {
                if let Some((end, generation, rest)) = place_type_at(message, at) {
                    let name = match rest {
                        PlaceName::Game => "DataModel".to_string(),
                        PlaceName::Services => "services".to_string(),
                        PlaceName::Index(index) if generation == self.generation => self
                            .classes
                            .get(index)
                            .cloned()
                            .unwrap_or_else(|| "Instance".to_string()),
                        PlaceName::Index(_) => "Instance".to_string(),
                    };
                    out.push_str(&name);
                    at = end;
                    continue;
                }
            }
            let c = message[at..].chars().next().unwrap_or(' ');
            out.push(c);
            at += c.len_utf8();
        }
        out
    }
}

enum PlaceName {
    Game,
    Services,
    Index(usize),
}

/// `P<gen>_<index>`, `P<gen>_G` or `P<gen>__S` at `at`.
fn place_type_at(text: &str, at: usize) -> Option<(usize, u32, PlaceName)> {
    let bytes = text.as_bytes();
    let mut i = at + 1;
    let digits = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == digits || i >= bytes.len() || bytes[i] != b'_' {
        return None;
    }
    let generation: u32 = text[digits..i].parse().ok()?;
    i += 1;
    let ends = |end: usize| {
        end >= bytes.len() || !(bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_')
    };
    if text[i..].starts_with("_S") && ends(i + 2) {
        return Some((i + 2, generation, PlaceName::Services));
    }
    if text[i..].starts_with('G') && ends(i + 1) {
        return Some((i + 1, generation, PlaceName::Game));
    }
    let start = i;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == start || !ends(i) {
        return None;
    }
    Some((
        i,
        generation,
        PlaceName::Index(text[start..i].parse().ok()?),
    ))
}

/// The checker's name for a script or module.
pub fn module_name(referent: Ref) -> String {
    format!("m{}", referent.value())
}

/// What a script's text becomes for the checker, and the modules it
/// requires.
#[derive(Debug, Default, PartialEq, Eq)]
pub struct Rewritten {
    pub source: String,
    pub requires: Vec<Ref>,
}

fn ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

/// A quoted name at the start of `s` (`"Part"` or `'Part'`): the name and
/// the bytes taken.
fn quoted(s: &str) -> Option<(&str, usize)> {
    let quote = *s.as_bytes().first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let end = s[1..].find(|c: char| c as u32 == u32::from(quote) || c == '\\' || c == '\n')? + 1;
    if s.as_bytes()[end] != quote {
        return None;
    }
    Some((&s[1..end], end + 1))
}

/// `name(0` padded with spaces to `width` bytes, or `None` if too long.
fn padded(call: &str, width: usize) -> Option<String> {
    if call.len() > width {
        return None;
    }
    Some(format!("{call}{}", " ".repeat(width - call.len())))
}

/// One step of an object path.
#[derive(Debug, PartialEq, Eq)]
enum Step<'a> {
    Parent,
    Child(&'a str),
    Service(&'a str),
}

/// An object path at the start of `s` (`script.Parent.Config`,
/// `game:GetService("ReplicatedStorage").Shared:WaitForChild("Util")`),
/// up to the `)` that closes `require(`: where it starts and its steps.
fn object_path(s: &str) -> Option<(&str, Vec<Step<'_>>)> {
    let start_len = s.bytes().take_while(|b| ident_byte(*b)).count();
    let root = &s[..start_len];
    if !matches!(root, "script" | "game" | "workspace") {
        return None;
    }
    let mut steps = Vec::new();
    let mut rest = &s[start_len..];
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        if rest.starts_with(')') {
            return Some((root, steps));
        }
        if let Some(after) = rest.strip_prefix('.') {
            let len = after.bytes().take_while(|b| ident_byte(*b)).count();
            if len == 0 {
                return None;
            }
            let name = &after[..len];
            steps.push(if name == "Parent" {
                Step::Parent
            } else {
                Step::Child(name)
            });
            rest = &after[len..];
        } else if let Some(after) = rest.strip_prefix('[') {
            let (name, used) = quoted(after.trim_start())?;
            let after = after.trim_start()[used..].trim_start().strip_prefix(']')?;
            steps.push(Step::Child(name));
            rest = after;
        } else {
            let after = rest.strip_prefix(':')?;
            let len = after.bytes().take_while(|b| ident_byte(*b)).count();
            let method = &after[..len];
            let after = after[len..].trim_start().strip_prefix('(')?.trim_start();
            let (name, used) = quoted(after)?;
            let mut after = after[used..].trim_start();
            if method == "WaitForChild" {
                // An optional timeout.
                if let Some(timeout) = after.strip_prefix(',') {
                    let close = timeout.find(')')?;
                    if timeout[..close].contains('(') {
                        return None;
                    }
                    after = &timeout[close..];
                }
            }
            let after = after.strip_prefix(')')?;
            steps.push(match method {
                "WaitForChild" | "FindFirstChild" => Step::Child(name),
                "GetService" if steps.is_empty() && root == "game" => Step::Service(name),
                _ => return None,
            });
            rest = after;
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Node {
    Game,
    Object(Ref),
}

/// Follows a path from `script` in `dom`.
fn resolve(dom: &WeakDom, script: Ref, root: &str, steps: &[Step<'_>]) -> Option<Ref> {
    let mut node = match root {
        "script" => Node::Object(script),
        "game" => Node::Game,
        _ => Node::Object(
            *dom.root_refs()
                .iter()
                .find(|r| dom.get(**r).is_some_and(|i| i.class() == "Workspace"))?,
        ),
    };
    for step in steps {
        node = match (step, node) {
            (Step::Parent, Node::Object(referent)) => match dom.parent(referent) {
                Some(parent) => Node::Object(parent),
                None => Node::Game,
            },
            (Step::Parent, Node::Game) => return None,
            (Step::Child(name), Node::Game) => Node::Object(
                *dom.root_refs()
                    .iter()
                    .find(|r| dom.get(**r).is_some_and(|i| i.name() == *name))?,
            ),
            (Step::Child(name), Node::Object(referent)) => Node::Object(
                *dom.get(referent)?
                    .children()
                    .iter()
                    .find(|r| dom.get(**r).is_some_and(|i| i.name() == *name))?,
            ),
            (Step::Service(class), Node::Game) => Node::Object(
                *dom.root_refs()
                    .iter()
                    .find(|r| dom.get(**r).is_some_and(|i| i.class() == *class))?,
            ),
            (Step::Service(_), Node::Object(_)) => return None,
        };
    }
    match node {
        Node::Object(referent) => Some(referent),
        Node::Game => None,
    }
}

/// The text the checker sees for `text`, the script `script` of `dom`
/// (see the module docs). Every rewrite takes exactly the bytes it
/// replaces, so lines and columns stay put.
pub fn rewrite(text: &str, dom: &WeakDom, script: Ref, known: &Known) -> Rewritten {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut requires = Vec::new();
    let mut copied = 0;
    let mut at = 0;
    while at < bytes.len() {
        let byte = bytes[at];
        let boundary = at == 0
            || !(ident_byte(bytes[at - 1]) || bytes[at - 1] == b'.' || bytes[at - 1] == b':');
        if !boundary || !(byte == b'I' || byte == b'g' || byte == b'r') {
            at += 1;
            continue;
        }
        let rest = &text[at..];
        let mut replaced: Option<(usize, String)> = None;
        let call = if let Some(after) = rest.strip_prefix("Instance.new(") {
            Some(("Instance.new(", "_I", after))
        } else {
            rest.strip_prefix("game:GetService(")
                .map(|after| ("game:GetService(", "_S", after))
        };
        if let Some((prefix, table, after)) = call {
            let trimmed = after.trim_start();
            let spaces = after.len() - trimmed.len();
            if let Some((name, used)) = quoted(trimmed) {
                let ok = is_identifier(name)
                    && if table == "_I" {
                        known.creatable.contains(name)
                    } else {
                        known.services.iter().any(|s| s == name)
                    };
                let width = prefix.len() + spaces + used;
                if let Some(call) = padded(&format!("{table}.{name}(0"), width).filter(|_| ok) {
                    replaced = Some((width, call));
                }
            }
        }
        if replaced.is_none() {
            if let Some(after) = rest.strip_prefix("require(") {
                let inner = after.trim_start();
                let lead = after.len() - inner.len();
                if let Some((root, steps)) = object_path(inner) {
                    let close = inner.find(')').unwrap_or(0);
                    let path = &inner[..close];
                    if path.is_ascii() {
                        if let Some(module) = resolve(dom, script, root, &steps)
                            .filter(|r| dom.get(*r).is_some_and(|i| i.class() == "ModuleScript"))
                        {
                            let name = format!("\"{}\"", module_name(module));
                            if let Some(new) = padded(&name, path.len()) {
                                let width = "require(".len() + lead + path.len();
                                replaced =
                                    Some((width, format!("require({}{new}", " ".repeat(lead))));
                                if !requires.contains(&module) {
                                    requires.push(module);
                                }
                            }
                        }
                    }
                }
            }
        }
        match replaced {
            Some((width, new)) => {
                out.push_str(&text[copied..at]);
                out.push_str(&new);
                at += width;
                copied = at;
            }
            None => at += 1,
        }
    }
    out.push_str(&text[copied..]);
    Rewritten {
        source: out,
        requires,
    }
}

/// What the checker found, at lines and UTF-16 columns (0-based).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Diag {
    pub line: usize,
    pub col: usize,
    pub end_line: usize,
    pub end_col: usize,
    pub error: bool,
    /// A lint (unused variable…) rather than a type error.
    pub lint: bool,
    pub code: String,
    pub message: String,
}

impl Diag {
    /// The label before the message: "Type error", "Lint (LocalUnused)".
    pub fn kind_label(&self) -> String {
        match (self.lint, self.error) {
            (true, _) => format!("{} {}", tr!("Совет", "Lint"), self.code),
            (false, true) if self.code == "syntax" => {
                tr!("Синтаксическая ошибка", "Syntax error").to_string()
            }
            (false, true) => tr!("Ошибка типа", "Type error").to_string(),
            (false, false) => tr!("Предупреждение", "Warning").to_string(),
        }
    }
}

/// Diagnostics the worker sent (`[{l,c,el,ec,s,k,code,m}]`), cleaned up.
pub fn parse_diags(json: &str, place: Option<&PlaceTypes>) -> Vec<Diag> {
    let value: serde_json::Value = serde_json::from_str(json).unwrap_or_default();
    let Some(items) = value.as_array() else {
        return Vec::new();
    };
    let number = |item: &serde_json::Value, key: &str| item[key].as_u64().unwrap_or(0) as usize;
    let mut out: Vec<Diag> = items
        .iter()
        .filter_map(|item| {
            let code = match &item["code"] {
                serde_json::Value::String(text) => text.clone(),
                serde_json::Value::Number(n) => n.to_string(),
                _ => String::new(),
            };
            // An unknown require: an object path the editor could not
            // follow (made at run time): not the user's mistake.
            if code == "1012" {
                return None;
            }
            let message = item["m"].as_str().unwrap_or_default();
            Some(Diag {
                line: number(item, "l"),
                col: number(item, "c"),
                end_line: number(item, "el"),
                end_col: number(item, "ec"),
                error: item["s"].as_str() == Some("error"),
                lint: item["k"].as_str() == Some("lint"),
                code,
                message: match place {
                    Some(place) => place.clean_message(message),
                    None => message.to_string(),
                },
            })
        })
        .collect();
    out.sort_by(|a, b| {
        (a.line, a.col, !a.error, &a.message).cmp(&(b.line, b.col, !b.error, &b.message))
    });
    out.dedup_by(|a, b| a.line == b.line && a.col == b.col && a.message == b.message);
    out
}

/// Lua 5.5's answer for a script that does not compile ("chunk:12:
/// unexpected symbol near 'x'", see packaging/luau-wasm/lua_check.cpp) as a
/// diagnostic: the line Lua names (1-based there), and in it the token the
/// message is "near" if it can be found there, else the whole line.
pub fn lua_diag(message: &str, text: &str) -> Option<Diag> {
    let rest = message.strip_prefix("chunk:")?;
    let (line, what) = rest.split_once(':')?;
    let line: usize = line.trim().parse().ok()?;
    let what = what.trim();
    let starts = crate::textops::line_starts(text);
    let index = line.saturating_sub(1).min(starts.len().saturating_sub(1));
    let body = crate::textops::line_text(text, &starts, index);
    let first = body.len() - body.trim_start().len();
    let (from, to) = match what.rsplit_once(" near ") {
        Some((_, "<eof>")) => (body.trim_end().len(), body.len()),
        Some((_, near)) => {
            let token = near
                .strip_prefix('\'')
                .and_then(|t| t.strip_suffix('\''))
                .unwrap_or(near);
            match body.find(token).filter(|_| !token.is_empty()) {
                Some(at) => (at, at + token.len()),
                None => (first, body.len()),
            }
        }
        None => (first, body.len()),
    };
    let (from, to) = if from >= to {
        // An empty line or the end of one: something to point at.
        (from.min(body.len()), (from + 1).min(body.len()).max(from))
    } else {
        (from, to)
    };
    Some(Diag {
        line: index,
        col: crate::textops::utf16_of(body, from),
        end_line: index,
        end_col: crate::textops::utf16_of(body, to).max(crate::textops::utf16_of(body, from) + 1),
        error: true,
        lint: false,
        code: "syntax".to_string(),
        message: what.to_string(),
    })
}

/// The script's mode comment: `--!strict`, `--!nonstrict`, `--!nocheck`.
pub fn mode_of(text: &str) -> &'static str {
    for line in text.lines().take(40) {
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        if let Some(mode) = line.strip_prefix("--!") {
            match mode.trim() {
                "strict" => return "strict",
                "nocheck" => return "nocheck",
                "nonstrict" => return "nonstrict",
                _ => continue,
            }
        }
        if !line.starts_with("--") {
            break;
        }
    }
    "nonstrict"
}

/// Shifts diagnostics after an edit that turned lines `first..=last_old`
/// into `first..=last_old + delta`: the ones on the edited lines go (the
/// next check brings them back), the ones below move.
pub fn shift(diags: &mut Vec<Diag>, first: usize, last_old: usize, delta: isize) {
    diags.retain(|d| d.end_line < first || d.line > last_old);
    for d in diags.iter_mut() {
        if d.line > last_old {
            d.line = (d.line as isize + delta).max(0) as usize;
            d.end_line = (d.end_line as isize + delta).max(0) as usize;
        }
    }
}

/// The lines an edit from `old` to `new` touched: the first, the last of
/// `old`, and how many lines were added (negative: removed).
pub fn changed_lines(old: &str, new: &str) -> (usize, usize, isize) {
    let prefix = old
        .bytes()
        .zip(new.bytes())
        .take_while(|(a, b)| a == b)
        .count();
    let max_suffix = old.len().min(new.len()) - prefix;
    let suffix = old
        .bytes()
        .rev()
        .zip(new.bytes().rev())
        .take(max_suffix)
        .take_while(|(a, b)| a == b)
        .count();
    // Bytes, not `str` slices: the prefix may end inside a character
    // («а» → «б» share their first byte), and a newline is never part of one.
    let first = old.as_bytes()[..prefix]
        .iter()
        .filter(|b| **b == b'\n')
        .count();
    let old_lines = old.as_bytes()[prefix..old.len() - suffix]
        .iter()
        .filter(|b| **b == b'\n')
        .count();
    let new_lines = new.as_bytes()[prefix..new.len() - suffix]
        .iter()
        .filter(|b| **b == b'\n')
        .count();
    (
        first,
        first + old_lines,
        new_lines as isize - old_lines as isize,
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn lua_errors_point_at_what_they_are_near() {
        let text = "local a = 1\nlocal b = = 2\nprint(b)";
        let diag = lua_diag("chunk:2: unexpected symbol near '='", text).unwrap();
        assert_eq!((diag.line, diag.col, diag.end_col), (1, 8, 9));
        assert!(diag.error);
        assert_eq!(diag.message, "unexpected symbol near '='");
        // The end of the script: the end of its last line.
        let text = "if x then\n  print(1)";
        let diag = lua_diag(
            "chunk:2: 'end' expected (to close 'if' at line 1) near <eof>",
            text,
        )
        .unwrap();
        assert_eq!((diag.line, diag.col, diag.end_col), (1, 10, 11));
        // A token not on the line: all of it, from its first non-space.
        let diag = lua_diag("chunk:1: something odd", "  x y").unwrap();
        assert_eq!((diag.line, diag.col, diag.end_col), (0, 2, 5));
        // Columns count UTF-16 units, as the editor's do.
        let diag = lua_diag("chunk:1: unexpected symbol near '@'", "local я = @").unwrap();
        assert_eq!(diag.col, 10);
        assert!(lua_diag("garbage", "x").is_none());
    }

    #[test]
    fn changed_lines_survives_a_changed_letter_inside_a_character() {
        // «а» is d0 b0 and «б» d0 b1: the common prefix ends mid-character.
        assert_eq!(changed_lines("x\nа", "x\nб"), (1, 1, 0));
        assert_eq!(changed_lines("é\n", "è\n\n"), (0, 0, 1));
    }

    use super::*;

    fn place() -> (WeakDom, Ref, Ref, Ref) {
        let mut dom = WeakDom::new();
        let workspace = dom.new_instance("Workspace", "Workspace", None);
        let storage = dom.new_instance("ReplicatedStorage", "ReplicatedStorage", None);
        dom.new_instance("Part", "Baseplate", Some(workspace));
        dom.new_instance("Part", "Name", Some(workspace));
        dom.new_instance("Model", "Odd \"one\"", Some(workspace));
        let config = dom.new_instance("ModuleScript", "Config", Some(storage));
        let script = dom.new_instance("Script", "Main", Some(workspace));
        (dom, workspace, config, script)
    }

    fn known() -> Known {
        Known {
            classes: [
                "Instance",
                "Workspace",
                "ReplicatedStorage",
                "Part",
                "BasePart",
                "Model",
                "ModuleScript",
                "Script",
                "DataModel",
                "Players",
            ]
            .iter()
            .map(|s| s.to_string())
            .collect(),
            services: vec![
                "Workspace".into(),
                "ReplicatedStorage".into(),
                "Players".into(),
            ],
            creatable: ["Part", "Model"].iter().map(|s| s.to_string()).collect(),
        }
    }

    #[test]
    fn place_types_extend_classes_with_children() {
        let (dom, workspace, _, script) = place();
        let types = PlaceTypes::build(&dom, 3, &known(), Api::shared());
        let ws = types.type_of(workspace).unwrap();
        assert!(types
            .defs
            .contains(&format!("declare extern type {ws} extends Workspace with")));
        assert!(types.defs.contains("\tBaseplate: P3_"));
        // A child named like a property is left out; odd names are quoted.
        assert!(!types.defs.contains("\tName: P3_"));
        assert!(types.defs.contains("[\"Odd \\\"one\\\"\"]: P3_"));
        assert!(types.defs.contains("\tParent: P3_G\n"));
        assert!(types.defs.contains("\tPlayers: (number) -> Players,"));
        assert!(types
            .defs
            .contains(&format!("\tWorkspace: (number) -> {ws},")));
        let env = types.env_defs(script);
        assert!(env.contains(&format!("declare workspace: {ws}\n")));
        assert!(env.contains(&format!(
            "declare script: {}\n",
            types.type_of(script).unwrap()
        )));
        assert_eq!(
            types.clean_message(&format!("Key 'Nope' not found in external type '{ws}'")),
            "Key 'Nope' not found in external type 'Workspace'"
        );
        assert_eq!(
            types.clean_message("Type 'P3_G' and 'XP3_1'"),
            "Type 'DataModel' and 'XP3_1'"
        );
    }

    #[test]
    fn rewrites_keep_columns() {
        let (dom, _, config, script) = place();
        let text = "local p = Instance.new(\"Part\", workspace)\nlocal q = Instance.new('Nope')\nlocal RS = game:GetService(\"ReplicatedStorage\")\nlocal C = require(script.Parent.Parent.ReplicatedStorage.Config)\nlocal D = require(game:GetService(\"ReplicatedStorage\"):WaitForChild(\"Config\", 5))\nlocal E = require(script.Missing)\nmyInstance.new(\"Part\")";
        let out = rewrite(text, &dom, script, &known());
        assert_eq!(out.source.len(), text.len());
        let lines: Vec<&str> = out.source.lines().collect();
        assert!(lines[0].starts_with("local p = _I.Part(0"));
        assert!(lines[0].ends_with(", workspace)"));
        assert_eq!(lines[1], "local q = Instance.new('Nope')");
        assert!(lines[2].starts_with("local RS = _S.ReplicatedStorage(0"));
        let name = module_name(config);
        assert!(lines[3].starts_with(&format!("local C = require(\"{name}\"")));
        assert!(lines[4].starts_with(&format!("local D = require(\"{name}\"")));
        assert!(lines[4].ends_with(')'));
        assert_eq!(lines[5], "local E = require(script.Missing)");
        assert_eq!(lines[6], "myInstance.new(\"Part\")");
        for (a, b) in text.lines().zip(out.source.lines()) {
            assert_eq!(a.len(), b.len());
        }
        assert_eq!(out.requires, vec![config]);
    }

    #[test]
    fn diagnostics_parse_and_shift() {
        let json = r#"[{"l":2,"c":4,"el":2,"ec":9,"s":"error","k":"type","code":1000,"m":"Type 'P1_G' could be nil"},
            {"l":0,"c":0,"el":0,"ec":1,"s":"error","k":"type","code":1012,"m":"Unknown require"},
            {"l":5,"c":6,"el":5,"ec":7,"s":"warning","k":"lint","code":"LocalUnused","m":"unused"}]"#;
        let mut diags = parse_diags(json, None);
        assert_eq!(diags.len(), 2);
        assert!(diags[0].error && !diags[0].lint && diags[0].code == "1000");
        assert!(diags[1].lint && !diags[1].error);
        // Two lines added at line 3: the one at line 5 moves down.
        shift(&mut diags, 3, 3, 2);
        assert_eq!(diags.iter().map(|d| d.line).collect::<Vec<_>>(), vec![2, 7]);
        // Line 2 edited: its diagnostic goes until the next check.
        shift(&mut diags, 2, 2, 0);
        assert_eq!(diags.len(), 1);
        assert_eq!(changed_lines("a\nb\nc", "a\nbx\ny\nc"), (1, 1, 1));
        assert_eq!(changed_lines("a\nb\nc", "a\nc"), (1, 2, -1));
        assert_eq!(mode_of("-- hi\n--!strict\nlocal x"), "strict");
        assert_eq!(mode_of("local x\n--!strict"), "nonstrict");
    }
}
