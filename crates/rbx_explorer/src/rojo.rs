//! A place as a Rojo project on disk, for the GitHub projects of the
//! Windows app.
//!
//! The project folder keeps the whole place (`<name>.rbxl`, everything
//! that isn't code) next to its scripts as files under `src/`, one file
//! per script, in the place's own hierarchy:
//!
//! ```text
//! src/ServerScriptService/Main.server.luau
//! src/ReplicatedStorage/Modules/Util.luau
//! src/StarterPlayer/StarterPlayerScripts/Camera.client.luau
//! src/Workspace/Door/Open.server.luau      (a script inside a model)
//! src/ServerScriptService/Main/Helper.luau (a script inside a script)
//! ```
//!
//! `default.project.json` maps each script file to its instance by name
//! and leaves everything else alone (`$ignoreUnknownInstances`), so
//! `rojo serve` syncs the code into the place open in Studio without
//! touching the rest — a "partially managed" Rojo project.
//!
//! The files are the scripts' source of truth: opening the project puts
//! what the files say into the place ([`overlay`]), and saving writes the
//! scripts back ([`files`]). A Rojo project made elsewhere (no
//! `.rbxnative` marker) keeps its own layout; [`sourcemap_entries`] finds
//! each script's file through `rojo sourcemap`.

use std::collections::{BTreeMap, HashSet};

use rbx_dom::{Ref, WeakDom};
use serde_json::{json, Map, Value};

use crate::document::is_script_class;

/// Where the scripts live in the project folder.
pub const SRC: &str = "src";

/// A script and the file it is kept in (a `/`-separated path relative to
/// the project folder).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Entry {
    pub path: String,
    pub referent: Ref,
}

/// Where every script of a place goes, and the Rojo tree that maps them.
#[derive(Clone, Debug, Default)]
pub struct Plan {
    pub entries: Vec<Entry>,
    /// The project file's `tree` (`DataModel` and its services).
    pub tree: Map<String, Value>,
    /// Scripts that got a file but no place in the project file: a
    /// sibling has the same name (a Rojo project can't tell them apart).
    pub unmapped: usize,
}

/// The file extension Rojo reads as `class`.
pub fn suffix(class: &str) -> &'static str {
    match class {
        "Script" => ".server.luau",
        "LocalScript" => ".client.luau",
        _ => ".luau",
    }
}

/// `name` as a file or folder name that works on Windows (and everywhere
/// else): no reserved characters, no trailing dots or spaces, no device
/// names.
pub fn sanitize(name: &str) -> String {
    let mut out: String = name
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if (c as u32) < 32 => '_',
            c => c,
        })
        .collect();
    while out.ends_with('.') || out.ends_with(' ') {
        out.pop();
    }
    let out = out.trim_start().to_string();
    if out.is_empty() {
        return "_".into();
    }
    let base = out.split('.').next().unwrap_or("").to_ascii_uppercase();
    let reserved = matches!(base.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((base.starts_with("COM") || base.starts_with("LPT"))
            && base.len() == 4
            && base.as_bytes()[3].is_ascii_digit());
    if reserved {
        format!("_{out}")
    } else {
        out
    }
}

/// The file and folder stem of each of `children`: [`sanitize`]d, unique
/// among them however Windows compares names (case-insensitively), in
/// order. A script whose name would read as another kind of script
/// (`Foo.server`) gets a `_`.
pub fn child_stems(dom: &WeakDom, children: &[Ref]) -> Vec<(Ref, String)> {
    let mut used: HashSet<String> = HashSet::new();
    let mut out = Vec::with_capacity(children.len());
    for &child in children {
        let Some(instance) = dom.get(child) else {
            continue;
        };
        let mut base = sanitize(instance.name());
        let lower = base.to_lowercase();
        if lower.ends_with(".server") || lower.ends_with(".client") || lower == "init" {
            base.push('_');
        }
        let mut stem = base.clone();
        let mut n = 2;
        while !used.insert(stem.to_lowercase()) {
            stem = format!("{base} ({n})");
            n += 1;
        }
        out.push((child, stem));
    }
    out
}

/// Where each script of `dom` (a place) goes, and the project tree.
pub fn plan(dom: &WeakDom) -> Plan {
    let mut plan = Plan::default();
    let mut tree = Map::new();
    tree.insert("$className".into(), json!("DataModel"));
    for (root, stem) in child_stems(dom, dom.root_refs()) {
        let Some(instance) = dom.get(root) else {
            continue;
        };
        let name = instance.name().to_string();
        if let Some(node) = visit(dom, root, SRC, &stem, &mut plan) {
            if name.starts_with('$') || tree.contains_key(&name) {
                plan.unmapped += count_paths(&node);
            } else {
                tree.insert(name, Value::Object(node));
            }
        }
    }
    plan.tree = tree;
    plan
}

fn count_paths(node: &Map<String, Value>) -> usize {
    let own = usize::from(node.contains_key("$path"));
    own + node
        .iter()
        .filter(|(key, _)| !key.starts_with('$'))
        .filter_map(|(_, value)| value.as_object())
        .map(count_paths)
        .sum::<usize>()
}

/// The project node of `referent` (kept at `dir/stem…`), if it is a script
/// or holds one.
fn visit(
    dom: &WeakDom,
    referent: Ref,
    dir: &str,
    stem: &str,
    plan: &mut Plan,
) -> Option<Map<String, Value>> {
    let instance = dom.get(referent)?;
    let class = instance.class();
    let script = is_script_class(class);
    let before = plan.entries.len();
    let mut node = Map::new();
    if script {
        let path = format!("{dir}/{stem}{}", suffix(class));
        plan.entries.push(Entry {
            path: path.clone(),
            referent,
        });
        node.insert("$path".into(), json!(path));
    } else {
        node.insert("$className".into(), json!(class));
    }
    node.insert("$ignoreUnknownInstances".into(), json!(true));
    let inner = format!("{dir}/{stem}");
    for (child, child_stem) in child_stems(dom, instance.children()) {
        let Some(child_node) = visit(dom, child, &inner, &child_stem, plan) else {
            continue;
        };
        let name = dom
            .get(child)
            .map(|i| i.name().to_string())
            .unwrap_or_default();
        if name.starts_with('$') || node.contains_key(&name) {
            plan.unmapped += count_paths(&child_node);
        } else {
            node.insert(name, Value::Object(child_node));
        }
    }
    if !script && plan.entries.len() == before {
        return None;
    }
    Some(node)
}

/// `default.project.json`: the plan's tree, with Wally's packages in
/// `ReplicatedStorage.Packages` when the project uses Wally.
pub fn project_file(name: &str, plan: &Plan, wally: bool) -> String {
    let mut tree = plan.tree.clone();
    if wally {
        let storage = tree
            .entry("ReplicatedStorage")
            .or_insert_with(|| json!({ "$className": "ReplicatedStorage" }));
        if let Some(storage) = storage.as_object_mut() {
            storage.insert("$ignoreUnknownInstances".into(), json!(true));
            storage.insert("Packages".into(), json!({ "$path": "Packages" }));
        }
    }
    let project = json!({
        "name": name,
        "servePort": 34872,
        "tree": Value::Object(tree),
    });
    let mut text = serde_json::to_string_pretty(&project).unwrap_or_default();
    text.push('\n');
    text
}

/// A script file's text as the place keeps it: no byte order mark, `\n`
/// line ends (Git on Windows may have checked it out with `\r\n`).
pub fn normalize(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    if text.contains('\r') {
        text.replace("\r\n", "\n")
    } else {
        text.to_string()
    }
}

/// What the files say that the place doesn't.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Overlay {
    /// Scripts whose file says something else: the file's text.
    pub changed: Vec<(Ref, String)>,
    /// Files with no script yet (made elsewhere, or pulled), shallowest
    /// first: `(path, text)`.
    pub added: Vec<(String, String)>,
}

/// Compares the project's script files (`files`: path → text) with the
/// place. `source` reads a script's text.
pub fn overlay(
    entries: &[Entry],
    files: &BTreeMap<String, String>,
    source: impl Fn(Ref) -> Option<String>,
) -> Overlay {
    let mut out = Overlay::default();
    let known: HashSet<String> = entries.iter().map(|e| e.path.to_lowercase()).collect();
    for entry in entries {
        let Some(text) = files.get(&entry.path) else {
            continue;
        };
        let text = normalize(text);
        if source(entry.referent).map(|s| normalize(&s)) != Some(text.clone()) {
            out.changed.push((entry.referent, text));
        }
    }
    for (path, text) in files {
        if !known.contains(&path.to_lowercase()) && new_script(path).is_some() {
            out.added.push((path.clone(), normalize(text)));
        }
    }
    out.added
        .sort_by_key(|(path, _)| (path.matches('/').count(), path.clone()));
    out
}

/// A script file with no script: the folders it is in under `src/` (the
/// first one is the service), its name and its class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NewScript {
    pub folders: Vec<String>,
    pub name: String,
    pub class: &'static str,
}

/// Reads a path under `src/` the way [`plan`] writes them.
pub fn new_script(path: &str) -> Option<NewScript> {
    let rest = path.strip_prefix(SRC)?.strip_prefix('/')?;
    let mut parts: Vec<&str> = rest.split('/').collect();
    let file = parts.pop()?;
    if parts.is_empty() || parts.iter().any(|p| p.is_empty() || *p == "..") {
        return None;
    }
    let lower = file.to_lowercase();
    let stem_len = if lower.ends_with(".luau") {
        file.len() - 5
    } else if lower.ends_with(".lua") {
        file.len() - 4
    } else {
        return None;
    };
    let stem = &file[..stem_len];
    let lower_stem = stem.to_lowercase();
    let (class, name) = if lower_stem.ends_with(".server") {
        ("Script", &stem[..stem.len() - 7])
    } else if lower_stem.ends_with(".client") {
        ("LocalScript", &stem[..stem.len() - 7])
    } else {
        ("ModuleScript", stem)
    };
    if name.is_empty() {
        return None;
    }
    Some(NewScript {
        folders: parts.iter().map(|p| p.to_string()).collect(),
        name: name.to_string(),
        class,
    })
}

/// The child of `children` kept under `stem` (as [`child_stems`] names
/// them), if any.
pub fn find_stem(dom: &WeakDom, children: &[Ref], stem: &str) -> Option<Ref> {
    let wanted = stem.to_lowercase();
    child_stems(dom, children)
        .into_iter()
        .find(|(_, s)| s.to_lowercase() == wanted)
        .map(|(r, _)| r)
}

/// The scripts of a Rojo project made elsewhere, found in its sourcemap
/// (`rojo sourcemap`: the instance tree with each instance's files):
/// instances are matched by name and class, the way Rojo pairs them.
pub fn sourcemap_entries(dom: &WeakDom, sourcemap: &Value) -> Vec<Entry> {
    fn walk(dom: &WeakDom, children: &[Ref], node: &Value, out: &mut Vec<Entry>) {
        let Some(kids) = node.get("children").and_then(Value::as_array) else {
            return;
        };
        let mut used: HashSet<Ref> = HashSet::new();
        for kid in kids {
            let name = kid.get("name").and_then(Value::as_str).unwrap_or_default();
            let class = kid
                .get("className")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let found = children.iter().copied().find(|r| {
                !used.contains(r)
                    && dom.get(*r).is_some_and(|i| {
                        i.name() == name && (class.is_empty() || i.class() == class)
                    })
            });
            let Some(found) = found else {
                continue;
            };
            used.insert(found);
            let Some(instance) = dom.get(found) else {
                continue;
            };
            if is_script_class(instance.class()) {
                let file = kid
                    .get("filePaths")
                    .and_then(Value::as_array)
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|p| p.replace('\\', "/"))
                    .find(|p| {
                        let lower = p.to_lowercase();
                        lower.ends_with(".lua") || lower.ends_with(".luau")
                    });
                if let Some(path) = file {
                    let path = path.trim_start_matches("./").to_string();
                    out.push(Entry {
                        path,
                        referent: found,
                    });
                }
            }
            walk(dom, instance.children(), kid, out);
        }
    }
    let mut out = Vec::new();
    walk(dom, dom.root_refs(), sourcemap, &mut out);
    out
}

/// A GitHub repository name from what the user typed (or the place's
/// name): Latin letters, digits, `-`, `_` and `.`; Cyrillic is spelled in
/// Latin letters, spaces become `-`.
pub fn repo_name(text: &str) -> String {
    let mut out = String::new();
    for c in text.trim().chars() {
        if c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.') {
            out.push(c);
        } else if c.is_whitespace() {
            if !out.ends_with('-') {
                out.push('-');
            }
        } else if let Some(latin) = translit(c) {
            let upper = c.is_uppercase();
            let mut chars = latin.chars();
            if let Some(first) = chars.next() {
                if upper {
                    out.push(first.to_ascii_uppercase());
                } else {
                    out.push(first);
                }
                out.extend(chars);
            }
        }
    }
    let out = out.trim_matches(|c| c == '-' || c == '.').to_string();
    let out: String = out.chars().take(100).collect();
    if out.is_empty() || out == "." || out == ".." {
        "roblox-place".into()
    } else {
        out
    }
}

fn translit(c: char) -> Option<&'static str> {
    let lower = c.to_lowercase().next().unwrap_or(c);
    Some(match lower {
        'а' => "a",
        'б' => "b",
        'в' => "v",
        'г' => "g",
        'д' => "d",
        'е' | 'э' => "e",
        'ё' => "yo",
        'ж' => "zh",
        'з' => "z",
        'и' => "i",
        'й' => "y",
        'к' => "k",
        'л' => "l",
        'м' => "m",
        'н' => "n",
        'о' => "o",
        'п' => "p",
        'р' => "r",
        'с' => "s",
        'т' => "t",
        'у' => "u",
        'ф' => "f",
        'х' => "h",
        'ц' => "ts",
        'ч' => "ch",
        'ш' => "sh",
        'щ' => "sch",
        'ы' => "y",
        'ю' => "yu",
        'я' => "ya",
        'ъ' | 'ь' => "",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn script(dom: &mut WeakDom, class: &str, name: &str, parent: Ref, source: &str) -> Ref {
        let r = dom.new_instance(class, name, Some(parent));
        let _ = dom.set_property(r, "Source", rbx_dom::Variant::String(source.into()));
        r
    }

    fn place() -> (WeakDom, Vec<Ref>) {
        let mut dom = WeakDom::new();
        let sss = dom.new_instance("ServerScriptService", "ServerScriptService", None);
        let rs = dom.new_instance("ReplicatedStorage", "ReplicatedStorage", None);
        let ws = dom.new_instance("Workspace", "Workspace", None);
        let _lighting = dom.new_instance("Lighting", "Lighting", None);
        let main = script(&mut dom, "Script", "Main", sss, "print(1)");
        let helper = script(&mut dom, "ModuleScript", "Helper", main, "return {}");
        let modules = dom.new_instance("Folder", "Modules", Some(rs));
        let util = script(&mut dom, "ModuleScript", "Util", modules, "return 1");
        let util2 = script(&mut dom, "ModuleScript", "util", modules, "return 2");
        let door = dom.new_instance("Model", "Door", Some(ws));
        let _part = dom.new_instance("Part", "Part", Some(door));
        let open = script(&mut dom, "Script", "Open", door, "-- open");
        let cam = script(&mut dom, "LocalScript", "Cam:1", ws, "");
        (dom, vec![main, helper, util, util2, open, cam])
    }

    #[test]
    fn plans_files_in_the_place_hierarchy() {
        let (dom, refs) = place();
        let plan = plan(&dom);
        let paths: Vec<(&str, Ref)> = plan
            .entries
            .iter()
            .map(|e| (e.path.as_str(), e.referent))
            .collect();
        assert_eq!(
            paths,
            vec![
                ("src/ServerScriptService/Main.server.luau", refs[0]),
                ("src/ServerScriptService/Main/Helper.luau", refs[1]),
                ("src/ReplicatedStorage/Modules/Util.luau", refs[2]),
                ("src/ReplicatedStorage/Modules/util (2).luau", refs[3]),
                ("src/Workspace/Door/Open.server.luau", refs[4]),
                ("src/Workspace/Cam_1.client.luau", refs[5]),
            ]
        );
        assert_eq!(plan.unmapped, 0);
        assert!(!plan.tree.contains_key("Lighting"));
        let project: Value = serde_json::from_str(&project_file("Game", &plan, true)).unwrap();
        let tree = &project["tree"];
        assert_eq!(
            tree["ServerScriptService"]["Main"]["$path"],
            "src/ServerScriptService/Main.server.luau"
        );
        assert_eq!(
            tree["ServerScriptService"]["Main"]["Helper"]["$path"],
            "src/ServerScriptService/Main/Helper.luau"
        );
        assert_eq!(tree["Workspace"]["Door"]["$className"], "Model");
        assert_eq!(tree["Workspace"]["Door"]["$ignoreUnknownInstances"], true);
        assert_eq!(
            tree["Workspace"]["Cam:1"]["$path"],
            "src/Workspace/Cam_1.client.luau"
        );
        assert_eq!(tree["ReplicatedStorage"]["Packages"]["$path"], "Packages");
        assert_eq!(project["name"], "Game");
    }

    #[test]
    fn same_names_get_files_but_not_project_nodes() {
        let mut dom = WeakDom::new();
        let sss = dom.new_instance("ServerScriptService", "ServerScriptService", None);
        script(&mut dom, "Script", "Script", sss, "");
        script(&mut dom, "Script", "Script", sss, "");
        let plan = plan(&dom);
        assert_eq!(plan.entries.len(), 2);
        assert_eq!(
            plan.entries[1].path,
            "src/ServerScriptService/Script (2).server.luau"
        );
        assert_eq!(plan.unmapped, 1);
    }

    #[test]
    fn sanitizes_windows_names() {
        assert_eq!(sanitize("a/b:c"), "a_b_c");
        assert_eq!(sanitize("con"), "_con");
        assert_eq!(sanitize("COM1.txt"), "_COM1.txt");
        assert_eq!(sanitize("dots..."), "dots");
        assert_eq!(sanitize(""), "_");
        assert_eq!(sanitize("Компьютер"), "Компьютер");
    }

    #[test]
    fn overlay_reads_changed_and_new_files() {
        let (dom, refs) = place();
        let plan = plan(&dom);
        let mut files = BTreeMap::new();
        files.insert(
            "src/ServerScriptService/Main.server.luau".to_string(),
            "\u{feff}print(2)\r\n".to_string(),
        );
        files.insert(
            "src/ReplicatedStorage/Modules/Util.luau".to_string(),
            "return 1".to_string(),
        );
        files.insert(
            "src/ServerScriptService/New/Thing.client.lua".to_string(),
            "x".to_string(),
        );
        files.insert(
            "src/ServerScriptService/Extra.luau".to_string(),
            "y".to_string(),
        );
        files.insert("README.md".to_string(), "z".to_string());
        let source = |r: Ref| match dom.get(r)?.properties().get("Source") {
            Some(rbx_dom::Variant::String(s)) => Some(s.clone()),
            _ => None,
        };
        let out = overlay(&plan.entries, &files, source);
        assert_eq!(out.changed, vec![(refs[0], "print(2)\n".to_string())]);
        assert_eq!(
            out.added,
            vec![
                (
                    "src/ServerScriptService/Extra.luau".to_string(),
                    "y".to_string()
                ),
                (
                    "src/ServerScriptService/New/Thing.client.lua".to_string(),
                    "x".to_string()
                ),
            ]
        );
        assert_eq!(
            new_script("src/ServerScriptService/New/Thing.client.lua"),
            Some(NewScript {
                folders: vec!["ServerScriptService".into(), "New".into()],
                name: "Thing".into(),
                class: "LocalScript",
            })
        );
        assert_eq!(new_script("src/Top.luau"), None);
        assert_eq!(new_script("src/a/../b.luau"), None);
        assert_eq!(new_script("lib/a/b.luau"), None);
        let sss = dom.root_refs()[0];
        let main = dom.get(sss).unwrap().children().to_vec();
        assert_eq!(find_stem(&dom, &main, "main"), Some(refs[0]));
    }

    #[test]
    fn sourcemap_maps_a_foreign_layout() {
        let (dom, refs) = place();
        let map = json!({
            "name": "Game", "className": "DataModel", "filePaths": ["default.project.json"],
            "children": [
                { "name": "ServerScriptService", "className": "ServerScriptService", "children": [
                    { "name": "Main", "className": "Script",
                      "filePaths": ["src\\server\\Main\\init.server.luau", "src\\server\\Main\\init.meta.json"],
                      "children": [ { "name": "Helper", "className": "ModuleScript",
                                      "filePaths": ["src/server/Main/Helper.lua"] } ] }
                ] },
                { "name": "Workspace", "className": "Workspace", "children": [
                    { "name": "Door", "className": "Model", "children": [
                        { "name": "Open", "className": "Script", "filePaths": ["./src/door.server.lua"] }
                    ] }
                ] }
            ]
        });
        let entries = sourcemap_entries(&dom, &map);
        assert_eq!(
            entries,
            vec![
                Entry {
                    path: "src/server/Main/init.server.luau".into(),
                    referent: refs[0]
                },
                Entry {
                    path: "src/server/Main/Helper.lua".into(),
                    referent: refs[1]
                },
                Entry {
                    path: "src/door.server.lua".into(),
                    referent: refs[4]
                },
            ]
        );
    }

    #[test]
    fn repo_names() {
        assert_eq!(repo_name("My Game"), "My-Game");
        assert_eq!(repo_name("Моя игра!"), "Moya-igra");
        assert_eq!(repo_name("  "), "roblox-place");
        assert_eq!(repo_name("a.b_c-d"), "a.b_c-d");
    }
}
