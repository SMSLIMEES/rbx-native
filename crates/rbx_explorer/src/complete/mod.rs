//! Script autocomplete: what could come next at the caret.
//!
//! No Luau type checker, just the patterns Roblox scripts are made of:
//!  - after `.` or `:`, the members of whatever is before it, followed
//!    through chains like
//!    `game:GetService("Players").LocalPlayer.Character:FindFirstChildOfClass("Humanoid")`,
//!    locals (`local hum = …`), annotations (`(part: BasePart)`), event
//!    handler parameters (`Players.PlayerAdded:Connect(function(player)`)
//!    and `for _, child in folder:GetChildren()` loops;
//!  - inside the string of `GetService("`, `Instance.new("`, `IsA("` and
//!    friends, the service or class names;
//!  - elsewhere, keywords, globals, libraries and the script's own names;
//!  - given the open place ([`World`]), the objects in it: `workspace.`
//!    lists the Workspace's children, `script.Parent.` the script's
//!    siblings, `:WaitForChild("` the children's names.

pub mod api;

use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap};
use std::hash::{Hash, Hasher};

use rbx_dom::{Ref, WeakDom};

use crate::highlight::{lex_line, line_states, Class as Token, State};
use api::{data_type, library, Api, MemberKind, TypeRef};

/// What a suggestion is, for its icon.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Keyword,
    Variable,
    Library,
    Function,
    Property,
    Event,
    Class,
    Enum,
    /// An object in the place (a child found by name).
    Object,
}

/// The place the script is in, so suggestions know its objects.
#[derive(Clone, Copy)]
pub struct World<'a> {
    pub dom: &'a WeakDom,
    /// The script being edited.
    pub script: Option<Ref>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Node {
    /// The `DataModel` (`game`): a place's root services are its children.
    Game,
    Ref(Ref),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Suggestion {
    pub label: String,
    /// The text that replaces the word at the caret.
    pub insert: String,
    /// Where the caret goes, counted back from the end of `insert`
    /// (1 to land between the parentheses of `Name()`).
    pub back: usize,
    pub kind: Kind,
    /// A type or signature, shown small.
    pub detail: String,
}

/// Suggestions for the word `start..end` (bytes; the caret is inside).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Completion {
    pub start: usize,
    pub end: usize,
    pub prefix: String,
    pub items: Vec<Suggestion>,
}

/// At most this many suggestions once something is typed (an empty
/// prefix lists everything, `Enum.` included: the strip scrolls).
const LIMIT: usize = 200;

/// Where to look for a member an `Instance` does not have: what
/// `script.Parent` or `FindFirstChild("…")` most often turn out to be.
const LIKELY_CLASSES: &[&str] = &[
    "BasePart",
    "Model",
    "Humanoid",
    "Player",
    "GuiButton",
    "TextBox",
    "TextLabel",
    "GuiObject",
    "ScreenGui",
    "Tool",
    "ClickDetector",
    "ProximityPrompt",
    "Sound",
    "Animator",
    "RemoteEvent",
    "RemoteFunction",
    "BindableEvent",
    "BindableFunction",
    "Attachment",
    "Camera",
];

/// What the script itself is, so `script.` knows its class.
pub fn complete(text: &str, caret: usize, script_class: &str, api: &Api) -> Option<Completion> {
    complete_in(text, caret, script_class, api, None)
}

/// [`complete`], knowing the place's objects.
pub fn complete_in(
    text: &str,
    caret: usize,
    script_class: &str,
    api: &Api,
    world: Option<World<'_>>,
) -> Option<Completion> {
    complete_with(text, caret, script_class, api, world, None)
}

/// [`complete_in`] for a caller that keeps the lexer's state at the start
/// of the caret's line (the editor does, per line): runs on every key, so
/// it must not lex the whole script to find out what the caret is in.
pub fn complete_with(
    text: &str,
    caret: usize,
    script_class: &str,
    api: &Api,
    world: Option<World<'_>>,
    line_state: Option<State>,
) -> Option<Completion> {
    if caret > text.len() || !text.is_char_boundary(caret) {
        return None;
    }
    let bytes = text.as_bytes();
    let mut start = caret;
    while start > 0 && is_ident(bytes[start - 1]) {
        start -= 1;
    }
    let mut end = caret;
    while end < bytes.len() && is_ident(bytes[end]) {
        end += 1;
    }
    let prefix = &text[start..caret];
    if prefix.as_bytes().first().is_some_and(u8::is_ascii_digit) {
        return None;
    }
    let line_start = text[..start].rfind('\n').map_or(0, |index| index + 1);
    let line_state = line_state.unwrap_or_else(|| state_at_line(text, line_start));
    let context = Context {
        text,
        api,
        script_class,
        world,
        line_start,
        line_state,
    };
    let candidates = match lexical_place(text, start, line_start, line_state) {
        Place::Comment => return None,
        Place::String { quote, open } => {
            let list = context.string_candidates(open)?;
            // Close the string unless it already is.
            let closing = if bytes.get(end) == Some(&quote) {
                ""
            } else if quote == b'"' {
                "\""
            } else {
                "'"
            };
            list.into_iter()
                .map(|mut item| {
                    item.insert.push_str(closing);
                    item
                })
                .collect()
        }
        Place::Code => {
            let before = start.checked_sub(1).map(|index| bytes[index]);
            match before {
                Some(sep @ (b'.' | b':'))
                    if !(sep == b'.' && start >= 2 && bytes[start - 2] == b'.') =>
                {
                    let parts = chain_before(text, start - 1)?;
                    let ty = context.resolve(&parts, chain_start(text, start - 1), 0);
                    context.members(&ty, sep as char)
                }
                _ => {
                    if prefix.is_empty() {
                        return None;
                    }
                    context.plain_candidates(start, end)
                }
            }
        }
    };
    let members = start > 0 && matches!(bytes[start - 1], b'.' | b':');
    let items = rank(candidates, prefix, members);
    if items.is_empty() {
        return None;
    }
    Some(Completion {
        start,
        end,
        prefix: prefix.to_string(),
        items,
    })
}

fn is_ident(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn is_keyword(word: &str) -> bool {
    api::KEYWORDS.contains(&word)
}

// ---- where the caret is, lexically ---------------------------------------

enum Place {
    Code,
    Comment,
    /// Inside a quoted string that opened at byte `open`.
    String {
        quote: u8,
        open: usize,
    },
}

/// The lexer's state at `line_start` (long strings and comments), the slow
/// way: lexing everything before it.
fn state_at_line(text: &str, line_start: usize) -> State {
    let line_index = text[..line_start].matches('\n').count();
    line_states(&text[..line_start])
        .get(line_index)
        .copied()
        .unwrap_or(State::Code)
}

/// What `at` is in; `line_start` is its line's start, where the lexer is
/// in `state`.
fn lexical_place(text: &str, at: usize, line_start: usize, state: State) -> Place {
    let line = &text[line_start..at];
    let mut last: Option<(Token, usize, usize)> = None;
    let mut offset = 0;
    let after = lex_line(line, state, &mut |class, token| {
        last = Some((class, offset, token.len()));
        offset += token.len();
    });
    if matches!(after, State::LongComment(_)) {
        return Place::Comment;
    }
    if matches!(after, State::LongString(_)) {
        return Place::Comment;
    }
    match last {
        Some((Token::Comment, _, _)) => Place::Comment,
        Some((Token::String, token_start, length)) => {
            let token = &line[token_start..token_start + length];
            let quote = token.as_bytes()[0];
            if quote != b'"' && quote != b'\'' {
                return Place::Comment;
            }
            // Still open: no closing quote (an escaped one does not count).
            let body = &token[1..];
            let closed = !body.is_empty()
                && body.as_bytes()[body.len() - 1] == quote
                && !body[..body.len() - 1].ends_with('\\');
            if closed {
                Place::Code
            } else {
                Place::String {
                    quote,
                    open: line_start + token_start,
                }
            }
        }
        _ => Place::Code,
    }
}

// ---- expression chains ---------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum Part {
    /// A name, with what came before it: `\0` (the root), `.` or `:`.
    Name(char, String),
    /// A call's argument text.
    Call(String),
    /// `[…]`: the key, when it is a string literal.
    Index(Option<String>),
}

/// The chain of names and calls ending just before byte `end`, such as
/// `game:GetService("Players").LocalPlayer` before a `.`.
fn chain_before(text: &str, end: usize) -> Option<Vec<Part>> {
    let bytes = text.as_bytes();
    let mut index = end;
    let mut parts = Vec::new();
    loop {
        while index > 0 && matches!(bytes[index - 1], b' ' | b'\t') {
            index -= 1;
        }
        if index == 0 {
            break;
        }
        let byte = bytes[index - 1];
        if byte == b')' || byte == b']' {
            let open = if byte == b')' { b'(' } else { b'[' };
            let close = index - 1;
            let mut depth = 0usize;
            let mut cursor = index;
            loop {
                if cursor == 0 {
                    return None;
                }
                cursor -= 1;
                if bytes[cursor] == byte {
                    depth += 1;
                } else if bytes[cursor] == open {
                    depth -= 1;
                    if depth == 0 {
                        break;
                    }
                }
            }
            parts.push(if byte == b')' {
                Part::Call(text[cursor + 1..close].to_string())
            } else {
                Part::Index(string_arg(&text[cursor + 1..close]).map(str::to_string))
            });
            index = cursor;
            continue;
        }
        if is_ident(byte) {
            let mut word_start = index;
            while word_start > 0 && is_ident(bytes[word_start - 1]) {
                word_start -= 1;
            }
            let word = &text[word_start..index];
            if word.as_bytes()[0].is_ascii_digit() || is_keyword(word) {
                break;
            }
            let mut sep = word_start;
            while sep > 0 && matches!(bytes[sep - 1], b' ' | b'\t') {
                sep -= 1;
            }
            if sep > 0
                && matches!(bytes[sep - 1], b'.' | b':')
                && !(sep > 1 && bytes[sep - 2] == b'.')
            {
                parts.push(Part::Name(bytes[sep - 1] as char, word.to_string()));
                index = sep - 1;
                continue;
            }
            parts.push(Part::Name('\0', word.to_string()));
            break;
        }
        break;
    }
    if parts.is_empty() {
        return None;
    }
    parts.reverse();
    Some(parts)
}

/// Where the chain before `end` begins (for looking up locals before it).
fn chain_start(text: &str, end: usize) -> usize {
    let bytes = text.as_bytes();
    let mut index = end;
    while index > 0 && bytes[index - 1] != b'\n' && bytes[index - 1] != b'=' {
        index -= 1;
    }
    index
}

/// The first argument, if it is a string literal.
fn string_arg(args: &str) -> Option<&str> {
    let args = args.trim_start();
    let quote = *args.as_bytes().first()?;
    if quote != b'"' && quote != b'\'' {
        return None;
    }
    let body = &args[1..];
    let close = body.find(quote as char)?;
    Some(&body[..close])
}

// ---- types ---------------------------------------------------------------

#[derive(Clone, Debug, PartialEq, Eq)]
enum Ty {
    Unknown,
    /// An instance of this class.
    Class(String),
    /// A value of this data type (or `string`).
    Data(&'static str),
    /// A data type's global table: `Vector3`, `CFrame`.
    Static(&'static str),
    /// `Instance` (`Instance.new`).
    InstanceStatic,
    Library(&'static str),
    /// `Enum`.
    Enums,
    /// `Enum.Material`.
    EnumType(String),
    /// An event, with its handler's parameter types.
    Signal(Vec<TypeRef>),
    /// An object of the place, and its class.
    Object(Node, String),
}

struct Context<'a> {
    text: &'a str,
    api: &'a Api,
    script_class: &'a str,
    world: Option<World<'a>>,
    /// Where the caret's line starts, and the lexer's state there.
    line_start: usize,
    line_state: State,
}

/// The names the script uses outside the caret's line (see
/// [`Context::each_word`]), kept between keys: typing changes that one line,
/// and lexing a long script on every key to collect them again heats a
/// phone up.
struct WordIndex {
    /// What the rest of the script was: its text before and after the
    /// caret's line, and the lexer's state after that line.
    key: (u64, u64, usize, State),
    /// Names longer than a letter, and how many times each is used.
    words: HashMap<String, usize>,
    /// Capitalised names written after a `.`.
    after_dot: BTreeSet<String>,
}

thread_local! {
    static WORD_INDEX: RefCell<Option<WordIndex>> = const { RefCell::new(None) };
}

fn hash_of(text: &str) -> u64 {
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    hasher.finish()
}

impl Context<'_> {
    fn type_of(&self, ty: &TypeRef) -> Ty {
        match ty {
            TypeRef::Class(name) => Ty::Class(name.clone()),
            TypeRef::Data(name) => data_type(name).map_or(Ty::Unknown, |data| Ty::Data(data.name)),
            TypeRef::Enum(_) => Ty::Data("EnumItem"),
            TypeRef::Primitive(name) if name == "string" => Ty::Data("string"),
            _ => Ty::Unknown,
        }
    }

    /// A type named in Luau (an annotation, or a table's result column).
    fn named(&self, name: &str) -> Ty {
        if name.is_empty() {
            return Ty::Unknown;
        }
        if let Some(data) = data_type(name) {
            return Ty::Data(data.name);
        }
        if self.api.is_class(name) {
            return Ty::Class(name.to_string());
        }
        Ty::Unknown
    }

    fn resolve(&self, parts: &[Part], at: usize, depth: usize) -> Ty {
        let mut ty = match parts.first() {
            Some(Part::Name('\0', name)) => self.root(name, at, depth),
            _ => Ty::Unknown,
        };
        let mut index = 1;
        while index < parts.len() {
            match &parts[index] {
                Part::Name(sep, name) => {
                    if let Some(Part::Call(args)) = parts.get(index + 1) {
                        ty = self.call(&ty, *sep, name, args);
                        index += 2;
                    } else {
                        ty = self.field(&ty, name);
                        index += 1;
                    }
                }
                Part::Index(Some(key)) => {
                    ty = match &ty {
                        Ty::Object(node, _) => self.child(*node, key).unwrap_or(Ty::Unknown),
                        _ => Ty::Unknown,
                    };
                    index += 1;
                }
                Part::Call(_) | Part::Index(None) => {
                    ty = Ty::Unknown;
                    index += 1;
                }
            }
        }
        ty
    }

    fn root(&self, name: &str, at: usize, depth: usize) -> Ty {
        if depth < 6 {
            if let Some(ty) = self.declared(name, at, depth) {
                return ty;
            }
        }
        // Plain Lua: its libraries, nothing of Roblox's.
        if self.lua() {
            return match api::libraries()
                .iter()
                .find(|(library, _)| *library == name)
            {
                Some((library, _)) => Ty::Library(library),
                None => Ty::Unknown,
            };
        }
        if let Some(world) = self.world {
            match name {
                "game" | "Game" => return Ty::Object(Node::Game, "DataModel".into()),
                "workspace" | "Workspace" => {
                    if let Some(ty) = self.service("Workspace") {
                        return ty;
                    }
                }
                "script" => {
                    if let Some(script) = world.script.filter(|r| world.dom.get(*r).is_some()) {
                        return self.object(script);
                    }
                }
                _ => {}
            }
        }
        if let Some((_, class)) = api::GLOBAL_OBJECTS
            .iter()
            .find(|(global, _)| *global == name)
        {
            return Ty::Class((*class).to_string());
        }
        match name {
            "script" => return Ty::Class(self.script_class.to_string()),
            "Enum" => return Ty::Enums,
            "Instance" => return Ty::InstanceStatic,
            _ => {}
        }
        if let Some((library, _)) = api::libraries()
            .iter()
            .find(|(library, _)| *library == name)
        {
            return Ty::Library(library);
        }
        if let Some(data) = data_type(name).filter(|data| !data.statics.is_empty()) {
            return Ty::Static(data.name);
        }
        Ty::Unknown
    }

    fn field(&self, ty: &Ty, name: &str) -> Ty {
        match ty {
            Ty::Object(node, class) => {
                if name == "Parent" {
                    return self.parent(*node);
                }
                if *node == Node::Game {
                    if let Some(ty) = self.service(name) {
                        return ty;
                    }
                }
                let member = self.api.member(class, name);
                match member {
                    // A property beats a child of the same name, in Roblox
                    // too; but an instance-typed one (`Workspace.Terrain`)
                    // is that child more often than not.
                    Some(member)
                        if member.kind != MemberKind::Property
                            || !matches!(member.ty, TypeRef::Class(_)) =>
                    {
                        self.field(&Ty::Class(class.clone()), name)
                    }
                    _ => self
                        .child(*node, name)
                        .unwrap_or_else(|| self.field(&Ty::Class(class.clone()), name)),
                }
            }
            Ty::Class(class) => match self
                .api
                .member(class, name)
                .or_else(|| self.likely_member(class, name))
            {
                Some(member) if member.kind == MemberKind::Event => {
                    Ty::Signal(member.params.iter().map(|(_, ty)| ty.clone()).collect())
                }
                Some(member) if member.kind == MemberKind::Property => self.type_of(&member.ty),
                Some(_) => Ty::Unknown,
                // `game.Players`, `game.Workspace`.
                None if class == "DataModel" && self.api.is_service(name) => {
                    Ty::Class(name.to_string())
                }
                None => Ty::Unknown,
            },
            Ty::Unknown => self.field(&Ty::Class("Instance".into()), name),
            Ty::Data(data) => data_type(data)
                .and_then(|data| {
                    data.members
                        .iter()
                        .find(|(member, kind, _)| *member == name && *kind == 'p')
                })
                .map_or(Ty::Unknown, |(_, _, result)| self.named(result)),
            Ty::Static(data) => data_type(data)
                .and_then(|data| data.statics.iter().find(|(member, _, _)| *member == name))
                .map_or(Ty::Unknown, |(_, _, result)| self.named(result)),
            Ty::Enums => Ty::EnumType(name.to_string()),
            Ty::EnumType(_) => Ty::Data("EnumItem"),
            _ => Ty::Unknown,
        }
    }

    fn call(&self, ty: &Ty, sep: char, name: &str, args: &str) -> Ty {
        match ty {
            Ty::Object(node, class) if sep == ':' => {
                let arg = string_arg(args);
                let found = match name {
                    "GetService" | "FindService" if *node == Node::Game => {
                        arg.and_then(|arg| self.service(arg))
                    }
                    "WaitForChild" | "FindFirstChild" => arg.and_then(|arg| self.child(*node, arg)),
                    "FindFirstChildOfClass" | "FindFirstChildWhichIsA" => arg.and_then(|arg| {
                        let world = self.world?;
                        self.children(*node)
                            .into_iter()
                            .find(|r| world.dom.get(*r).is_some_and(|i| i.class() == arg))
                            .map(|r| self.object(r))
                    }),
                    "FindFirstAncestor" => arg.and_then(|arg| {
                        let world = self.world?;
                        let Node::Ref(mut at) = *node else {
                            return None;
                        };
                        while let Some(parent) = world.dom.parent(at) {
                            if world.dom.get(parent)?.name() == arg {
                                return Some(self.object(parent));
                            }
                            at = parent;
                        }
                        None
                    }),
                    "Clone" => Some(ty.clone()),
                    _ => None,
                };
                found.unwrap_or_else(|| self.call(&Ty::Class(class.clone()), sep, name, args))
            }
            Ty::Class(class) if sep == ':' => {
                let class_arg = || {
                    string_arg(args)
                        .filter(|arg| self.api.is_class(arg))
                        .map_or(Ty::Class("Instance".into()), |arg| {
                            Ty::Class(arg.to_string())
                        })
                };
                match name {
                    "GetService" | "FindService" => class_arg(),
                    "FindFirstChildOfClass"
                    | "FindFirstChildWhichIsA"
                    | "FindFirstAncestorOfClass"
                    | "FindFirstAncestorWhichIsA" => class_arg(),
                    "Clone" => ty.clone(),
                    "WaitForChild"
                    | "FindFirstChild"
                    | "FindFirstAncestor"
                    | "FindFirstDescendant" => Ty::Class("Instance".into()),
                    "GetPropertyChangedSignal" | "GetAttributeChangedSignal" => {
                        Ty::Signal(Vec::new())
                    }
                    _ => self
                        .api
                        .member(class, name)
                        .or_else(|| self.likely_member(class, name))
                        .filter(|member| member.kind == MemberKind::Function)
                        .map_or(Ty::Unknown, |member| self.type_of(&member.ty)),
                }
            }
            Ty::Unknown if sep == ':' => self.call(&Ty::Class("Instance".into()), sep, name, args),
            Ty::InstanceStatic if name == "new" || name == "fromExisting" => string_arg(args)
                .filter(|arg| self.api.is_class(arg))
                .map_or(Ty::Class("Instance".into()), |arg| {
                    Ty::Class(arg.to_string())
                }),
            Ty::Static(data) => data_type(data)
                .and_then(|data| data.statics.iter().find(|(member, _, _)| *member == name))
                .map_or(Ty::Unknown, |(_, _, result)| self.named(result)),
            Ty::Data(data) => data_type(data)
                .and_then(|data| {
                    data.members
                        .iter()
                        .find(|(member, kind, _)| *member == name && *kind == 'm')
                })
                .map_or(Ty::Unknown, |(_, _, result)| self.named(result)),
            Ty::Signal(_) => match name {
                "Connect" | "Once" | "ConnectParallel" => Ty::Data("RBXScriptConnection"),
                _ => Ty::Unknown,
            },
            Ty::Library(library_name) => library(library_name)
                .and_then(|members| members.iter().find(|(member, _, _)| *member == name))
                .map_or(Ty::Unknown, |(_, _, result)| self.named(result)),
            _ => Ty::Unknown,
        }
    }

    // ---- the place's objects ---------------------------------------------

    fn object(&self, referent: Ref) -> Ty {
        let class = self
            .world
            .and_then(|world| world.dom.get(referent))
            .map_or("Instance", |instance| instance.class());
        Ty::Object(Node::Ref(referent), class.to_string())
    }

    fn children(&self, node: Node) -> Vec<Ref> {
        let Some(world) = self.world else {
            return Vec::new();
        };
        match node {
            Node::Game => world.dom.root_refs().to_vec(),
            Node::Ref(referent) => world
                .dom
                .get(referent)
                .map(|instance| instance.children().to_vec())
                .unwrap_or_default(),
        }
    }

    /// The first child named `name`, as Roblox's `FindFirstChild` finds it.
    fn child(&self, node: Node, name: &str) -> Option<Ty> {
        let world = self.world?;
        self.children(node)
            .into_iter()
            .find(|r| world.dom.get(*r).is_some_and(|i| i.name() == name))
            .map(|r| self.object(r))
    }

    /// A service at the place's root, by class (or name).
    fn service(&self, name: &str) -> Option<Ty> {
        let world = self.world?;
        let roots = world.dom.root_refs();
        roots
            .iter()
            .find(|r| world.dom.get(**r).is_some_and(|i| i.class() == name))
            .or_else(|| {
                roots
                    .iter()
                    .find(|r| world.dom.get(**r).is_some_and(|i| i.name() == name))
            })
            .map(|r| self.object(*r))
    }

    fn parent(&self, node: Node) -> Ty {
        let (Some(world), Node::Ref(referent)) = (self.world, node) else {
            return Ty::Unknown;
        };
        match world.dom.parent(referent) {
            Some(parent) => self.object(parent),
            // A root of a place is a service, whose parent is `game`.
            None if self.service("Workspace").is_some() => {
                Ty::Object(Node::Game, "DataModel".into())
            }
            None => Ty::Unknown,
        }
    }

    /// For a plain `Instance`, the member of the most likely class that has
    /// one called `name`.
    fn likely_member(&self, class: &str, name: &str) -> Option<&api::Member> {
        if class != "Instance" {
            return None;
        }
        LIKELY_CLASSES
            .iter()
            .find_map(|likely| self.api.member(likely, name))
    }

    /// What the script says `name` is, looking back from `at`: the
    /// nearest `local name = …`, `name = …`, `name: Type`, event handler
    /// parameter or `for` loop variable.
    fn declared(&self, name: &str, at: usize, depth: usize) -> Option<Ty> {
        let text = self.text;
        let bytes = text.as_bytes();
        let limit = at.min(text.len());
        let mut search = limit;
        while let Some(found) = text[..search].rfind(name) {
            search = found;
            let end = found + name.len();
            let bounded = (found == 0 || !is_ident(bytes[found - 1]))
                && (end >= bytes.len() || !is_ident(bytes[end]));
            if !bounded || end > limit {
                if found == 0 {
                    break;
                }
                continue;
            }
            if let Some(ty) = self.declaration_at(found, end, depth) {
                return Some(ty);
            }
            if found == 0 {
                break;
            }
        }
        None
    }

    fn declaration_at(&self, start: usize, end: usize, depth: usize) -> Option<Ty> {
        let text = self.text;
        let bytes = text.as_bytes();
        let line_start = text[..start].rfind('\n').map_or(0, |index| index + 1);
        let line_end = text[end..]
            .find('\n')
            .map_or(text.len(), |index| end + index);
        let before = text[line_start..start].trim();
        let after = text[end..line_end].trim_start();

        // `: Type` right after the name.
        let annotation = after
            .strip_prefix(':')
            .map(str::trim_start)
            .map(|rest| &rest[..rest.bytes().take_while(|byte| is_ident(*byte)).count()])
            .filter(|ty| !ty.is_empty());

        // `for name`, `for _, name in source`.
        if before == "for"
            || (before.starts_with("for ") && !before.contains(" in ") && !before.contains('='))
        {
            let second = before.ends_with(',');
            let source = after
                .strip_prefix("in")
                .filter(|rest| rest.starts_with([' ', '\t', '(']));
            return Some(match source {
                Some(source) if second => {
                    self.element_type(source.split(" do").next().unwrap_or(source))
                }
                _ => Ty::Unknown,
            });
        }

        let is_local =
            before == "local" || before.ends_with(" local") || before.ends_with("\tlocal");
        if is_local || before.is_empty() {
            if is_local {
                if let Some(ty) = annotation {
                    return Some(self.named(ty));
                }
            }
            // `= expression`, not `==`.
            let rest = after
                .strip_prefix('=')
                .filter(|rest| !rest.starts_with('='));
            if let Some(rest) = rest {
                let rhs_start = line_end - rest.len();
                let mut rhs_end = text[rhs_start..line_end]
                    .find("--")
                    .map_or(line_end, |index| rhs_start + index);
                while rhs_end > rhs_start
                    && matches!(bytes[rhs_end - 1], b' ' | b'\t' | b';' | b'\r')
                {
                    rhs_end -= 1;
                }
                let rhs = &text[rhs_start..rhs_end];
                let rhs = rhs.trim_start();
                if rhs.starts_with(['"', '\'']) || rhs.starts_with("[[") {
                    return Some(Ty::Data("string"));
                }
                let Some(parts) = chain_before(text, rhs_end) else {
                    return Some(Ty::Unknown);
                };
                return Some(self.resolve(&parts, rhs_start, depth + 1));
            }
            if is_local {
                return Some(Ty::Unknown);
            }
            return None;
        }

        // A function's parameter: `function(a, name`, `function f(name: T`.
        if before.ends_with('(') || before.ends_with(',') {
            let head = self.parameter_list_head(start)?;
            if let Some(ty) = annotation {
                return Some(self.named(ty));
            }
            return Some(
                self.handler_parameter(head, start, depth)
                    .unwrap_or(Ty::Unknown),
            );
        }
        None
    }

    /// If `start` is inside a function's parameter list, where that list's
    /// `(` is.
    fn parameter_list_head(&self, start: usize) -> Option<usize> {
        let text = self.text;
        let open = text[..start].rfind('(')?;
        if text[open + 1..start].contains([')', '\n']) {
            return None;
        }
        let head = text[..open].trim_end();
        // `function`, `function name`, `function a.b:c`.
        let bytes = head.as_bytes();
        let mut name_start = head.len();
        while name_start > 0
            && (is_ident(bytes[name_start - 1]) || matches!(bytes[name_start - 1], b'.' | b':'))
        {
            name_start -= 1;
        }
        let word = &head[name_start..];
        let keyword_end = if word == "function" {
            head.len()
        } else {
            head[..name_start].trim_end().len()
        };
        let keyword = head[..keyword_end].strip_suffix("function")?;
        if keyword.bytes().last().is_some_and(is_ident) {
            return None;
        }
        Some(open)
    }

    /// The type of a handler's parameter: `X.Event:Connect(function(a, name)`.
    fn handler_parameter(&self, open: usize, start: usize, depth: usize) -> Option<Ty> {
        let text = self.text;
        let position = text[open + 1..start].matches(',').count();
        let head = text[..open].trim_end().strip_suffix("function")?.trim_end();
        let head = head.strip_suffix('(')?.trim_end();
        let method = ["ConnectParallel", "Connect", "Once"]
            .into_iter()
            .find(|method| head.ends_with(method))?;
        let colon = text[..head.len() - method.len()]
            .trim_end()
            .len()
            .checked_sub(1)?;
        if text.as_bytes().get(colon) != Some(&b':') {
            return None;
        }
        let parts = chain_before(text, colon)?;
        match self.resolve(&parts, chain_start(text, colon), depth + 1) {
            Ty::Signal(params) => Some(
                params
                    .get(position)
                    .map_or(Ty::Unknown, |ty| self.type_of(ty)),
            ),
            _ => None,
        }
    }

    /// What `for _, item in <source>` iterates over.
    fn element_type(&self, source: &str) -> Ty {
        for (method, class) in [
            ("GetChildren", "Instance"),
            ("GetDescendants", "Instance"),
            ("GetPlayers", "Player"),
            ("GetTouchingParts", "BasePart"),
            ("GetPartsInPart", "BasePart"),
            ("GetPartBoundsInBox", "BasePart"),
            ("GetPartBoundsInRadius", "BasePart"),
            ("GetConnectedParts", "BasePart"),
            ("GetTagged", "Instance"),
        ] {
            if source.contains(&format!(":{method}(")) {
                return Ty::Class(class.to_string());
            }
        }
        Ty::Unknown
    }

    // ---- candidate lists ---------------------------------------------------

    fn members(&self, ty: &Ty, sep: char) -> Vec<Suggestion> {
        let mut out = Vec::new();
        match ty {
            Ty::Object(node, class) => {
                out = self.members(&Ty::Class(class.clone()), sep);
                if sep == '.' && *node != Node::Game {
                    let taken: BTreeSet<String> =
                        out.iter().map(|item| item.label.clone()).collect();
                    let mut seen = BTreeSet::new();
                    if let Some(world) = self.world {
                        for child in self.children(*node) {
                            let Some(instance) = world.dom.get(child) else {
                                continue;
                            };
                            let name = instance.name();
                            let simple = !name.is_empty()
                                && name.bytes().all(is_ident)
                                && !name.as_bytes()[0].is_ascii_digit()
                                && !is_keyword(name);
                            if simple && !taken.contains(name) && seen.insert(name.to_string()) {
                                out.push(named(name, Kind::Object, instance.class()));
                            }
                        }
                    }
                }
            }
            Ty::Class(class) => {
                for member in self.api.members(class) {
                    match (member.kind, sep) {
                        (MemberKind::Function, ':') => out.push(method(member)),
                        (MemberKind::Property, '.') => out.push(Suggestion {
                            label: member.name.clone(),
                            insert: member.name.clone(),
                            back: 0,
                            kind: Kind::Property,
                            detail: member.ty.label(),
                        }),
                        (MemberKind::Event, '.') => out.push(Suggestion {
                            label: member.name.clone(),
                            insert: member.name.clone(),
                            back: 0,
                            kind: Kind::Event,
                            detail: tr!("событие", "event").into(),
                        }),
                        (MemberKind::Callback, '.') => out.push(Suggestion {
                            label: member.name.clone(),
                            insert: member.name.clone(),
                            back: 0,
                            kind: Kind::Function,
                            detail: "callback".into(),
                        }),
                        _ => {}
                    }
                }
                if class == "DataModel" && sep == '.' {
                    for service in self.api.services() {
                        out.push(named(service, Kind::Class, tr!("служба", "service")));
                    }
                }
            }
            Ty::Unknown => {
                // Most unknowns are instances (a child found by name).
                out = self.members(&Ty::Class("Instance".into()), sep);
                if sep == '.' {
                    for word in self.words_after_dot() {
                        out.push(named(&word, Kind::Variable, ""));
                    }
                }
            }
            Ty::Data(data) => {
                if let Some(data) = data_type(data) {
                    for (name, kind, result) in data.members {
                        match (kind, sep) {
                            ('p', '.') => out.push(named(name, Kind::Property, result)),
                            ('m', ':') => out.push(call_suggestion(name, result)),
                            _ => {}
                        }
                    }
                }
            }
            Ty::Static(data) if sep == '.' => {
                if let Some(data) = data_type(data) {
                    for (name, kind, result) in data.statics {
                        out.push(if *kind == 'f' {
                            call_suggestion(name, result)
                        } else {
                            named(name, Kind::Property, result)
                        });
                    }
                }
            }
            Ty::InstanceStatic if sep == '.' => {
                out.push(call_suggestion("new", "Instance"));
                out.push(call_suggestion("fromExisting", "Instance"));
            }
            Ty::Library(name) if sep == '.' => {
                if let Some(members) = library(name) {
                    for (member, kind, result) in members {
                        out.push(if *kind == 'f' {
                            call_suggestion(member, result)
                        } else {
                            named(member, Kind::Property, result)
                        });
                    }
                }
            }
            Ty::Enums if sep == '.' => {
                for name in self.api.enum_names() {
                    out.push(named(name, Kind::Enum, "Enum"));
                }
            }
            Ty::EnumType(name) => match sep {
                '.' => {
                    for item in self.api.enum_items(name).unwrap_or_default() {
                        out.push(named(item, Kind::Enum, name));
                    }
                }
                _ => out.push(call_suggestion("GetEnumItems", "")),
            },
            Ty::Signal(_) if sep == ':' => {
                return self.members(&Ty::Data("RBXScriptSignal"), sep);
            }
            _ => {}
        }
        out
    }

    /// Inside `GetService("…")`, `Instance.new("…")`, `IsA("…")`.
    fn string_candidates(&self, open: usize) -> Option<Vec<Suggestion>> {
        // Class and service names are Roblox's.
        if self.lua() {
            return None;
        }
        let before = self.text[..open].trim_end();
        let paren = before.strip_suffix('(')?.trim_end();
        let bytes = paren.as_bytes();
        let mut word_start = paren.len();
        while word_start > 0 && is_ident(bytes[word_start - 1]) {
            word_start -= 1;
        }
        let function = &paren[word_start..];
        let receiver = paren[..word_start].trim_end();
        if matches!(function, "WaitForChild" | "FindFirstChild") {
            let colon = receiver.len().checked_sub(1)?;
            if !receiver.ends_with(':') {
                return None;
            }
            let parts = chain_before(self.text, colon)?;
            let Ty::Object(node, _) = self.resolve(&parts, chain_start(self.text, colon), 0) else {
                return None;
            };
            let world = self.world?;
            let mut seen = BTreeSet::new();
            return Some(
                self.children(node)
                    .into_iter()
                    .filter_map(|child| world.dom.get(child))
                    .filter(|instance| seen.insert(instance.name().to_string()))
                    .map(|instance| named(instance.name(), Kind::Object, instance.class()))
                    .collect(),
            );
        }
        let names: Vec<(&str, Kind, &str)> = match function {
            "GetService" | "FindService" => self
                .api
                .services()
                .iter()
                .map(|name| (name.as_str(), Kind::Class, tr!("служба", "service")))
                .collect(),
            "new" if receiver.ends_with("Instance.") => self
                .api
                .creatable()
                .iter()
                .map(|name| (name.as_str(), Kind::Class, tr!("класс", "class")))
                .collect(),
            "IsA"
            | "FindFirstChildOfClass"
            | "FindFirstChildWhichIsA"
            | "FindFirstAncestorOfClass"
            | "FindFirstAncestorWhichIsA"
            | "GetPropertyChangedSignal" => {
                if function == "GetPropertyChangedSignal" {
                    let colon = receiver.len().checked_sub(1)?;
                    let parts = chain_before(self.text, colon)?;
                    let ty = self.resolve(&parts, chain_start(self.text, colon), 0);
                    let class = match ty {
                        Ty::Class(class) | Ty::Object(_, class) => class,
                        _ => "Instance".to_string(),
                    };
                    return Some(
                        self.api
                            .members(&class)
                            .into_iter()
                            .filter(|member| member.kind == MemberKind::Property)
                            .map(|member| named(&member.name, Kind::Property, &member.ty.label()))
                            .collect(),
                    );
                }
                self.api
                    .class_names()
                    .iter()
                    .map(|name| (name.as_str(), Kind::Class, tr!("класс", "class")))
                    .collect()
            }
            _ => return None,
        };
        Some(
            names
                .into_iter()
                .map(|(name, kind, detail)| named(name, kind, detail))
                .collect(),
        )
    }

    /// Whether the script is plain Lua 5.5 (see [`crate::highlight::Dialect`]).
    fn lua(&self) -> bool {
        crate::highlight::dialect() == crate::highlight::Dialect::Lua55
    }

    /// [`Context::plain_candidates`] for plain Lua: its keywords, basic
    /// functions and libraries, and the script's own names.
    fn lua_candidates(&self, start: usize, end: usize) -> Vec<Suggestion> {
        let mut out = Vec::new();
        for keyword in api::LUA_KEYWORDS {
            let insert = if api::LUA_KEYWORDS_SPACED.contains(keyword) {
                format!("{keyword} ")
            } else {
                (*keyword).to_string()
            };
            out.push(Suggestion {
                label: (*keyword).to_string(),
                insert,
                back: 0,
                kind: Kind::Keyword,
                detail: String::new(),
            });
        }
        for (name, signature) in api::LUA_GLOBAL_FUNCTIONS {
            out.push(Suggestion {
                label: (*name).to_string(),
                insert: format!("{name}()"),
                back: 1,
                kind: Kind::Function,
                detail: (*signature).to_string(),
            });
        }
        for name in api::LUA_GLOBAL_OTHER {
            out.push(named(name, Kind::Variable, ""));
        }
        for (name, _) in api::LUA_LIBRARIES {
            out.push(named(name, Kind::Library, tr!("библиотека", "library")));
        }
        let taken: BTreeSet<String> = out.iter().map(|item| item.label.clone()).collect();
        for word in self.words(start, end) {
            if !taken.contains(&word) {
                out.push(named(&word, Kind::Variable, ""));
            }
        }
        out
    }

    /// Plain names: keywords, globals, libraries, the script's own words.
    fn plain_candidates(&self, start: usize, end: usize) -> Vec<Suggestion> {
        if self.lua() {
            return self.lua_candidates(start, end);
        }
        let mut out = Vec::new();
        for keyword in api::KEYWORDS {
            let insert = if api::KEYWORDS_SPACED.contains(keyword) {
                format!("{keyword} ")
            } else {
                (*keyword).to_string()
            };
            out.push(Suggestion {
                label: (*keyword).to_string(),
                insert,
                back: 0,
                kind: Kind::Keyword,
                detail: String::new(),
            });
        }
        for (name, signature) in api::GLOBAL_FUNCTIONS {
            out.push(Suggestion {
                label: (*name).to_string(),
                insert: format!("{name}()"),
                back: 1,
                kind: Kind::Function,
                detail: (*signature).to_string(),
            });
        }
        for (name, class) in api::GLOBAL_OBJECTS {
            out.push(named(name, Kind::Variable, class));
        }
        for name in api::GLOBAL_OTHER {
            out.push(named(name, Kind::Variable, ""));
        }
        for (name, _) in api::LIBRARIES {
            out.push(named(name, Kind::Library, tr!("библиотека", "library")));
        }
        for data in api::DATA_TYPES
            .iter()
            .filter(|data| !data.statics.is_empty())
        {
            out.push(named(data.name, Kind::Library, tr!("тип", "type")));
        }
        let taken: BTreeSet<String> = out.iter().map(|item| item.label.clone()).collect();
        for word in self.words(start, end) {
            if !taken.contains(&word) {
                out.push(named(&word, Kind::Variable, ""));
            }
        }
        out
    }

    /// The names the script uses, outside strings and comments, except the
    /// word being typed (`start..end`).
    fn words(&self, start: usize, end: usize) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        self.with_index(|index| out.extend(index.words.keys().cloned()));
        self.each_word_on_caret_line(|word, at, _| {
            if (at + word.len() < start || at > end) && word.len() > 1 {
                out.insert(word.to_string());
            }
        });
        out
    }

    /// Names the script writes after a `.` (`.Character`, `.Humanoid`).
    fn words_after_dot(&self) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        self.with_index(|index| out.extend(index.after_dot.iter().cloned()));
        self.each_word_on_caret_line(|word, _, after_dot| {
            if after_dot && word.as_bytes()[0].is_ascii_uppercase() {
                out.insert(word.to_string());
            }
        });
        out
    }

    /// Where the caret's line ends (its `\n`, or the end of the text).
    fn line_end(&self) -> usize {
        self.text[self.line_start..]
            .find('\n')
            .map_or(self.text.len(), |index| self.line_start + index)
    }

    /// The words of the caret's line, as [`each_word`] gives them.
    fn each_word_on_caret_line(&self, visit: impl FnMut(&str, usize, bool)) {
        let line = &self.text[self.line_start..self.line_end()];
        each_word(line, self.line_state, self.line_start, visit);
    }

    /// Calls `visit` with the index of the words outside the caret's line,
    /// building it if the rest of the script changed since the last time.
    fn with_index(&self, visit: impl FnOnce(&WordIndex)) {
        let line_end = self.line_end();
        let after_line = {
            let line = &self.text[self.line_start..line_end];
            lex_line(line, self.line_state, &mut |_, _| {})
        };
        let before = &self.text[..self.line_start];
        let rest = self.text.get(line_end + 1..).unwrap_or("");
        let key = (
            hash_of(before),
            hash_of(rest),
            self.text.len() - (line_end - self.line_start),
            after_line,
        );
        WORD_INDEX.with(|cell| {
            let mut cell = cell.borrow_mut();
            if cell.as_ref().is_none_or(|index| index.key != key) {
                let mut words: HashMap<String, usize> = HashMap::new();
                let mut after_dot = BTreeSet::new();
                let mut add = |word: &str, _: usize, dotted: bool| {
                    if word.len() > 1 {
                        *words.entry(word.to_string()).or_default() += 1;
                    }
                    if dotted && word.as_bytes()[0].is_ascii_uppercase() {
                        after_dot.insert(word.to_string());
                    }
                };
                // The lines before end where the caret's line starts, so
                // their last line's state is the caret line's own.
                if !before.is_empty() {
                    each_word(&before[..before.len() - 1], State::Code, 0, &mut add);
                }
                if line_end < self.text.len() {
                    each_word(rest, after_line, line_end + 1, &mut add);
                }
                *cell = Some(WordIndex {
                    key,
                    words,
                    after_dot,
                });
            }
            if let Some(index) = cell.as_ref() {
                visit(index);
            }
        });
    }
}

/// Calls `visit(word, offset, after_a_dot)` for each name in `text` (lines,
/// the first starting in lexer state `state`), outside strings and
/// comments; `base` is added to the offsets.
fn each_word(text: &str, mut state: State, base: usize, mut visit: impl FnMut(&str, usize, bool)) {
    let mut line_start = base;
    for line in text.split('\n') {
        let mut offset = 0;
        let mut previous: Option<u8> = None;
        state = lex_line(line, state, &mut |class, token| {
            let first = token.as_bytes().first().copied();
            let word = matches!(
                class,
                Token::Text | Token::Function | Token::Builtin | Token::Type
            ) && first.is_some_and(|byte| byte.is_ascii_alphabetic() || byte == b'_')
                && token.bytes().all(is_ident);
            if word {
                visit(token, line_start + offset, previous == Some(b'.'));
            }
            if let Some(last) = token.trim_end().bytes().last() {
                if !token.trim().is_empty() {
                    previous = Some(last);
                }
            }
            offset += token.len();
        });
        line_start += line.len() + 1;
    }
}

fn named(name: &str, kind: Kind, detail: &str) -> Suggestion {
    Suggestion {
        label: name.to_string(),
        insert: name.to_string(),
        back: 0,
        kind,
        detail: detail.to_string(),
    }
}

fn call_suggestion(name: &str, result: &str) -> Suggestion {
    Suggestion {
        label: name.to_string(),
        insert: format!("{name}()"),
        back: 1,
        kind: Kind::Function,
        detail: result.to_string(),
    }
}

fn method(member: &api::Member) -> Suggestion {
    let result = member.ty.label();
    Suggestion {
        label: member.name.clone(),
        insert: format!("{}()", member.name),
        back: usize::from(!member.params.is_empty()),
        kind: Kind::Function,
        detail: if result.is_empty() {
            member.signature()
        } else {
            format!("{} → {result}", member.signature())
        },
    }
}

/// Keeps what matches the prefix, best first: same-case prefix, any-case
/// prefix, then the prefix anywhere inside; after a `.` or `:`, properties
/// and methods before events before names merely seen in the script;
/// then shorter first, then alphabetically.
fn rank(candidates: Vec<Suggestion>, prefix: &str, members: bool) -> Vec<Suggestion> {
    let priority = |item: &Suggestion| -> u8 {
        if !members {
            return 0;
        }
        // The place's own objects first: `workspace.` is mostly typed to
        // reach one of them.
        match item.kind {
            Kind::Object => 0,
            Kind::Event => 2,
            Kind::Variable => 3,
            _ => 1,
        }
    };
    let lower = prefix.to_lowercase();
    let mut scored: Vec<(u8, Suggestion)> = candidates
        .into_iter()
        .filter(|item| item.label != prefix)
        .filter_map(|item| {
            let label_lower = item.label.to_lowercase();
            let score = if prefix.is_empty() || item.label.starts_with(prefix) {
                0
            } else if label_lower.starts_with(&lower) {
                1
            } else if prefix.len() >= 2 && label_lower.contains(&lower) {
                2
            } else {
                return None;
            };
            Some((score, item))
        })
        .collect();
    scored.sort_by(|(a_score, a), (b_score, b)| {
        a_score
            .cmp(b_score)
            .then_with(|| priority(a).cmp(&priority(b)))
            .then_with(|| {
                if prefix.is_empty() {
                    std::cmp::Ordering::Equal
                } else {
                    a.label.len().cmp(&b.label.len())
                }
            })
            .then_with(|| a.label.to_lowercase().cmp(&b.label.to_lowercase()))
            .then_with(|| a.label.cmp(&b.label))
    });
    let mut seen = BTreeSet::new();
    scored
        .into_iter()
        .map(|(_, item)| item)
        .filter(|item| seen.insert(item.label.clone()))
        .take(if prefix.is_empty() { usize::MAX } else { LIMIT })
        .collect()
}

#[cfg(test)]
mod tests;
