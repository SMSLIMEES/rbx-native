//! Projects: a place kept in a folder as a Git repository with its
//! scripts as Rojo files (the layout is `crates/rbx_explorer/src/rojo.rs`'s),
//! connected to a GitHub repository. Blocking work: call off the UI
//! thread.
//!
//! ```text
//! <name>/
//!   <name>.rbxl            the whole place
//!   src/…                  every script, one file each
//!   default.project.json   Rojo: which file is which script
//!   wally.toml             Wally's packages (when the project uses them)
//!   rokit.toml             the tool versions (Rokit / Aftman)
//!   .rbxnative/project.json  this app's note: the place file, the Roblox place
//! ```
//!
//! A Rojo project made elsewhere (no `.rbxnative`) works too: the app
//! builds its place with `rojo build` and finds the scripts' files with
//! `rojo sourcemap`.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::lang::t;
use crate::tools::{git_command, run, Log, Tools};

pub const MARKER: &str = ".rbxnative/project.json";
pub const PROJECT_FILE: &str = "default.project.json";

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    /// Made by this app: everything in `src/` is the place's scripts.
    #[default]
    App,
    /// A Rojo project from elsewhere.
    Rojo,
}

#[derive(Clone, Debug, Default)]
pub struct Project {
    pub dir: PathBuf,
    pub name: String,
    /// The place file's name in `dir`.
    pub place: String,
    pub layout: Layout,
    pub universe: String,
    pub place_id: String,
    /// `owner/name` on GitHub, if the remote is there.
    pub repo: String,
    pub branch: String,
    pub changes: usize,
    pub ahead: usize,
    pub behind: usize,
}

impl Project {
    pub fn place_path(&self) -> PathBuf {
        self.dir.join(&self.place)
    }

    pub fn rojo(&self) -> bool {
        self.dir.join(PROJECT_FILE).is_file()
    }

    pub fn wally(&self) -> bool {
        self.dir.join("wally.toml").is_file()
    }

    pub fn to_json(&self) -> Value {
        json!({
            "dir": self.dir.display().to_string(),
            "name": self.name,
            "place": self.place,
            "layout": if self.layout == Layout::App { "app" } else { "rojo" },
            "universe": self.universe,
            "placeId": self.place_id,
            "repo": self.repo,
            "url": if self.repo.is_empty() { String::new() } else { crate::github::web_url(&self.repo) },
            "branch": self.branch,
            "changes": self.changes,
            "ahead": self.ahead,
            "behind": self.behind,
            "rojo": self.rojo(),
            "wally": self.wally(),
        })
    }
}

pub fn read_marker(dir: &Path) -> Option<Value> {
    let text = std::fs::read_to_string(dir.join(MARKER)).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn write_marker(project: &Project) -> std::io::Result<()> {
    let path = project.dir.join(MARKER);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let value = json!({
        "version": 1,
        "name": project.name,
        "place": project.place,
        "universe": project.universe,
        "placeId": project.place_id,
    });
    let mut text = serde_json::to_string_pretty(&value).unwrap_or_default();
    text.push('\n');
    write_if_changed(&path, text.as_bytes())
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The project in folder `dir`, if it is one: this app's (a marker) or
/// any Rojo project (a `default.project.json`).
pub fn in_dir(dir: &Path) -> Option<Project> {
    if let Some(marker) = read_marker(dir) {
        let name = text(&marker, "name");
        let name = if name.is_empty() {
            folder_name(dir)
        } else {
            name
        };
        let place = text(&marker, "place");
        return Some(Project {
            dir: dir.to_path_buf(),
            place: if place.is_empty() {
                format!("{name}.rbxl")
            } else {
                place
            },
            name,
            layout: Layout::App,
            universe: text(&marker, "universe"),
            place_id: text(&marker, "placeId"),
            ..Project::default()
        });
    }
    if dir.join(PROJECT_FILE).is_file() {
        let name = std::fs::read_to_string(dir.join(PROJECT_FILE))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .map(|v| text(&v, "name"))
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| folder_name(dir));
        let file = file_stem(&name);
        return Some(Project {
            dir: dir.to_path_buf(),
            place: format!("{file}.rbxl"),
            name,
            layout: Layout::Rojo,
            ..Project::default()
        });
    }
    None
}

/// The project a place file belongs to: the folder it is in.
pub fn of_place(path: &Path) -> Option<Project> {
    let dir = path.parent()?;
    let project = in_dir(dir)?;
    let file = path.file_name()?.to_string_lossy().to_string();
    (file.eq_ignore_ascii_case(&project.place)).then_some(project)
}

/// `name` as a file name: no characters Windows refuses, spaces as `-`.
pub fn file_stem(name: &str) -> String {
    let out: String = name
        .trim()
        .chars()
        .map(|c| match c {
            '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*' => '_',
            c if c.is_whitespace() => '-',
            c if (c as u32) < 32 => '_',
            c => c,
        })
        .collect();
    let out = out.trim_end_matches(['.', ' ']).to_string();
    if out.is_empty() {
        "place".into()
    } else {
        out
    }
}

/// Text as the page compares it: no byte order mark, `\n` line ends.
pub fn normalize_text(text: &str) -> String {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    text.replace("\r\n", "\n")
}

fn folder_name(dir: &Path) -> String {
    dir.file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| "project".into())
}

/// Whether `rel` (from the page) stays inside the project folder.
pub fn safe_relative(rel: &str) -> bool {
    let path = Path::new(rel);
    !rel.is_empty()
        && !rel.contains(':')
        && path.components().all(|c| matches!(c, Component::Normal(_)))
}

fn write_if_changed(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if std::fs::read(path).is_ok_and(|old| old == bytes) {
        return Ok(());
    }
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    std::fs::write(path, bytes)
}

/// Every script file under `src/` (`/`-separated paths).
pub fn script_files(dir: &Path) -> Vec<String> {
    let mut out = Vec::new();
    let mut stack = vec![(dir.join("src"), "src".to_string())];
    while let Some((path, rel)) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&path) else {
            continue;
        };
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            let child_rel = format!("{rel}/{name}");
            let child = entry.path();
            if child.is_dir() {
                stack.push((child, child_rel));
            } else {
                let lower = name.to_lowercase();
                if lower.ends_with(".lua") || lower.ends_with(".luau") {
                    out.push(child_rel);
                }
            }
        }
    }
    out.sort();
    out
}

/// What the files under `src/` say (the page compares them with the place).
pub fn read_scripts(dir: &Path) -> BTreeMap<String, String> {
    script_files(dir)
        .into_iter()
        .filter_map(|rel| {
            let text = std::fs::read(dir.join(&rel)).ok()?;
            Some((rel, String::from_utf8_lossy(&text).into_owned()))
        })
        .collect()
}

/// Writes the page's files (path → text). `prune`: script files under
/// `src/` the page didn't send are deleted (scripts gone from the place).
/// Returns how many files were written and removed.
pub fn write_files(
    dir: &Path,
    files: &Map<String, Value>,
    prune: bool,
) -> Result<(usize, usize), String> {
    let mut written = 0;
    for (rel, text) in files {
        if !safe_relative(rel) {
            continue;
        }
        let Some(text) = text.as_str() else {
            continue;
        };
        let path = dir.join(rel);
        let same = std::fs::read(&path)
            .is_ok_and(|old| normalize_text(&String::from_utf8_lossy(&old)) == text);
        if !same {
            write_if_changed(&path, text.as_bytes()).map_err(|e| format!("{rel}: {e}"))?;
            written += 1;
        }
    }
    let mut removed = 0;
    if prune {
        let keep: std::collections::HashSet<String> =
            files.keys().map(|k| k.to_lowercase()).collect();
        for rel in script_files(dir) {
            if !keep.contains(&rel.to_lowercase()) && std::fs::remove_file(dir.join(&rel)).is_ok() {
                removed += 1;
            }
        }
        remove_empty_dirs(&dir.join("src"));
    }
    Ok((written, removed))
}

fn remove_empty_dirs(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    let mut empty = true;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if !remove_empty_dirs(&path) {
                empty = false;
            }
        } else {
            empty = false;
        }
    }
    if empty {
        let _ = std::fs::remove_dir(dir);
    }
    empty
}

// ---- the files a new project starts with -----------------------------------

pub fn gitignore() -> &'static str {
    "# Wally's downloads (`wally install` brings them back)\nPackages/\nServerPackages/\nDevPackages/\n\n# Made by tools\nsourcemap.json\n*.rbxl.lock\n*.rbxlx.lock\n\n# Windows\nThumbs.db\ndesktop.ini\n"
}

pub fn gitattributes() -> &'static str {
    "# Scripts keep Unix line ends on every computer.\n*.lua text eol=lf\n*.luau text eol=lf\n*.json text eol=lf\n*.toml text eol=lf\n*.md text eol=lf\n\n# Roblox files are binary.\n*.rbxl binary\n*.rbxm binary\n*.rbxlx -diff\n*.rbxmx -diff\n"
}

pub fn wally_toml(owner: &str, name: &str) -> String {
    let scope: String = owner
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    let package: String = name
        .to_lowercase()
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '-'
            }
        })
        .collect();
    format!(
        "[package]\nname = \"{scope}/{package}\"\nversion = \"0.1.0\"\nregistry = \"https://github.com/UpliftGames/wally-index\"\nrealm = \"shared\"\n\n[dependencies]\n# Example: Promise = \"evaera/promise@4.0.0\"\n"
    )
}

pub fn rokit_toml(rojo: &str, wally: Option<&str>) -> String {
    let mut out = String::from(
        "# The tools this project uses: `rokit install` (or Aftman) fetches them.\n[tools]\n",
    );
    out.push_str(&format!("rojo = \"rojo-rbx/rojo@{rojo}\"\n"));
    if let Some(wally) = wally {
        out.push_str(&format!("wally = \"UpliftGames/wally@{wally}\"\n"));
    }
    out
}

pub fn readme(name: &str, place: &str, rojo: bool, wally: bool) -> String {
    let mut out = format!("# {name}\n\n");
    out.push_str(&t(
        &format!("Плейс Roblox, подключённый к GitHub в RobloxExplorer.\n\n- `{place}` — весь плейс (откройте его в Roblox Studio или RobloxExplorer);\n- `src/` — все скрипты, по файлу на скрипт, в иерархии плейса.\n"),
        &format!("A Roblox place connected to GitHub with RobloxExplorer.\n\n- `{place}` — the whole place (open it in Roblox Studio or RobloxExplorer);\n- `src/` — every script, one file each, in the place's hierarchy.\n"),
    ));
    if rojo {
        out.push_str(&t(
            "\n## Rojo\n\nОткройте плейс в Studio и выполните `rojo serve`, затем подключитесь плагином Rojo: скрипты из `src/` синхронизируются в плейс, остальное он не трогает.\n",
            "\n## Rojo\n\nOpen the place in Studio, run `rojo serve` and connect with the Rojo plugin: the scripts in `src/` sync into the place, nothing else is touched.\n",
        ));
    }
    if wally {
        out.push_str(&t(
            "\n## Wally\n\nДобавьте пакеты в `[dependencies]` файла `wally.toml` и выполните `wally install`: они появятся в `ReplicatedStorage.Packages`.\n",
            "\n## Wally\n\nAdd packages under `[dependencies]` in `wally.toml` and run `wally install`: they show up in `ReplicatedStorage.Packages`.\n",
        ));
    }
    out
}

// ---- git -------------------------------------------------------------------

pub struct Git<'a> {
    pub exe: &'a Path,
    pub dir: &'a Path,
    pub token: Option<&'a str>,
    pub log: &'a Log,
}

impl Git<'_> {
    pub fn run(&self, args: &[&str]) -> Result<String, String> {
        let mut cmd = git_command(self.exe, self.dir, self.token);
        cmd.args(args);
        (self.log)(format!("> git {}", args.join(" ")));
        run(cmd, self.log, "git")
    }

    /// The same, quietly (status queries).
    pub fn query(&self, args: &[&str]) -> Option<String> {
        let mut cmd = git_command(self.exe, self.dir, self.token);
        cmd.args(args);
        let output = cmd.output().ok()?;
        output
            .status
            .success()
            .then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    /// Makes sure commits have an author: the user's Git settings, or the
    /// GitHub account's name and no-reply address for this repository.
    pub fn ensure_identity(&self, name: &str, email: &str) {
        let has = |key: &str| {
            self.query(&["config", key])
                .is_some_and(|v| !v.trim().is_empty())
        };
        if !has("user.name") {
            let _ = self.query(&["config", "user.name", name]);
        }
        if !has("user.email") {
            let _ = self.query(&["config", "user.email", email]);
        }
    }

    /// Branch, changed files, commits ahead of and behind the remote.
    pub fn status(&self) -> (String, usize, usize, usize) {
        let Some(text) = self.query(&["status", "--porcelain=v2", "--branch"]) else {
            return (String::new(), 0, 0, 0);
        };
        parse_status(&text)
    }

    pub fn remote_repo(&self) -> String {
        self.query(&["remote", "get-url", "origin"])
            .and_then(|url| crate::github::full_name(&url))
            .unwrap_or_default()
    }

    /// Commits everything (if anything changed) and pushes; a remote that
    /// moved on is rebased onto first. Returns whether a commit was made.
    pub fn commit_and_push(&self, message: &str) -> Result<bool, String> {
        self.run(&["add", "-A"])?;
        let staged = self
            .query(&["diff", "--cached", "--name-only"])
            .is_some_and(|s| !s.trim().is_empty());
        if staged {
            self.run(&["commit", "-q", "-m", message])?;
        }
        if self.query(&["remote"]).is_some_and(|r| r.trim().is_empty()) {
            return Ok(staged);
        }
        let branch = self
            .query(&["rev-parse", "--abbrev-ref", "HEAD"])
            .map(|b| b.trim().to_string())
            .unwrap_or_else(|| "main".into());
        if self.run(&["push", "-u", "origin", &branch]).is_err() {
            (self.log)(t(
                "GitHub не принял отправку — забираю чужие изменения и пробую снова.",
                "GitHub refused the push — fetching the other changes and trying again.",
            ));
            if let Err(error) = self.run(&["pull", "--rebase", "origin", &branch]) {
                let _ = self.query(&["rebase", "--abort"]);
                return Err(t(
                    &format!("Изменения на GitHub конфликтуют с вашими — разрешите конфликт в Git (например, в VS Code). {error}"),
                    &format!("The changes on GitHub conflict with yours — resolve the conflict in Git (for example in VS Code). {error}"),
                ));
            }
            self.run(&["push", "-u", "origin", &branch])?;
        }
        Ok(staged)
    }
}

pub fn parse_status(text: &str) -> (String, usize, usize, usize) {
    let (mut branch, mut changes, mut ahead, mut behind) = (String::new(), 0, 0, 0);
    for line in text.lines() {
        if let Some(head) = line.strip_prefix("# branch.head ") {
            branch = head.trim().to_string();
        } else if let Some(ab) = line.strip_prefix("# branch.ab ") {
            for part in ab.split_whitespace() {
                if let Some(n) = part.strip_prefix('+') {
                    ahead = n.parse().unwrap_or(0);
                } else if let Some(n) = part.strip_prefix('-') {
                    behind = n.parse().unwrap_or(0);
                }
            }
        } else if !line.starts_with('#') && !line.trim().is_empty() {
            changes += 1;
        }
    }
    (branch, changes, ahead, behind)
}

// ---- the projects this computer knows ----------------------------------------

/// `projects.json`: every project opened here, to find the one a Roblox
/// place is connected to.
pub fn load_index(file: &Path) -> Vec<Value> {
    std::fs::read_to_string(file)
        .ok()
        .and_then(|t| serde_json::from_str::<Vec<Value>>(&t).ok())
        .unwrap_or_default()
}

pub fn remember(file: &Path, project: &Project) {
    let dir = project.dir.display().to_string();
    let mut list = load_index(file);
    list.retain(|p| p.get("dir").and_then(Value::as_str) != Some(dir.as_str()));
    list.insert(
        0,
        json!({
            "dir": dir, "name": project.name, "placeId": project.place_id,
            "universe": project.universe, "repo": project.repo,
        }),
    );
    list.truncate(50);
    if let Some(parent) = file.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(file, Value::Array(list).to_string());
}

/// The project connected to Roblox place `place`, if its folder is there.
pub fn for_place(file: &Path, place: &str) -> Option<Value> {
    if place.is_empty() {
        return None;
    }
    load_index(file).into_iter().find(|p| {
        p.get("placeId").and_then(Value::as_str) == Some(place)
            && p.get("dir")
                .and_then(Value::as_str)
                .is_some_and(|d| Path::new(d).join(MARKER).is_file())
    })
}

/// Builds a Rojo project's place with `rojo build`, and keeps the built
/// file out of Git (`.git/info/exclude`).
pub fn build_place(tools: &Tools, project: &Project) -> Result<(), String> {
    let rojo = tools.rojo()?;
    let mut cmd = crate::proc::command(&rojo);
    cmd.current_dir(&project.dir)
        .args(["build", PROJECT_FILE, "-o"])
        .arg(&project.place);
    (tools.log)(format!("> rojo build {PROJECT_FILE} -o {}", project.place));
    run(cmd, &tools.log, "rojo build")?;
    if project.layout == Layout::Rojo {
        let exclude = project.dir.join(".git").join("info").join("exclude");
        let current = std::fs::read_to_string(&exclude).unwrap_or_default();
        if !current.lines().any(|l| l.trim() == project.place) {
            let _ = std::fs::create_dir_all(exclude.parent().unwrap_or(&project.dir));
            let _ = std::fs::write(&exclude, format!("{current}\n{}\n", project.place));
        }
    }
    Ok(())
}

/// `rojo sourcemap` of a Rojo project made elsewhere.
pub fn sourcemap(tools: &Tools, dir: &Path) -> Result<Value, String> {
    let rojo = tools.rojo()?;
    let mut cmd = crate::proc::command(&rojo);
    cmd.current_dir(dir).args(["sourcemap", PROJECT_FILE]);
    let quiet: Log = std::sync::Arc::new(|_| {});
    let out = run(cmd, &quiet, "rojo sourcemap")?;
    serde_json::from_str(&out).map_err(|e| format!("rojo sourcemap: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("proj-test-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn finds_projects() {
        let dir = temp("find");
        assert!(in_dir(&dir).is_none());
        let project = Project {
            dir: dir.clone(),
            name: "Game".into(),
            place: "Game.rbxl".into(),
            place_id: "20".into(),
            universe: "10".into(),
            ..Project::default()
        };
        write_marker(&project).unwrap();
        let found = of_place(&dir.join("game.rbxl")).unwrap();
        assert_eq!(found.layout, Layout::App);
        assert_eq!(found.place_id, "20");
        assert!(of_place(&dir.join("Other.rbxl")).is_none());
        let index = dir.join("projects.json");
        remember(&index, &found);
        assert_eq!(for_place(&index, "20").unwrap()["name"], "Game");
        assert!(for_place(&index, "21").is_none());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn finds_foreign_rojo_projects() {
        let dir = temp("rojo");
        std::fs::write(dir.join(PROJECT_FILE), r#"{"name": "my game", "tree": {}}"#).unwrap();
        let found = in_dir(&dir).unwrap();
        assert_eq!(found.layout, Layout::Rojo);
        assert_eq!(found.name, "my game");
        assert_eq!(found.place, "my-game.rbxl");
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn writes_and_prunes_script_files() {
        let dir = temp("write");
        std::fs::create_dir_all(dir.join("src/Old")).unwrap();
        std::fs::write(dir.join("src/Old/Gone.luau"), "x").unwrap();
        std::fs::write(dir.join("src/Same.luau"), "a\r\nb").unwrap();
        std::fs::write(dir.join("src/notes.txt"), "keep").unwrap();
        let mut files = Map::new();
        files.insert("src/Same.luau".into(), json!("a\nb"));
        files.insert("src/New/One.server.luau".into(), json!("print(1)"));
        files.insert("../evil.luau".into(), json!("no"));
        files.insert("C:/evil.luau".into(), json!("no"));
        let (written, removed) = write_files(&dir, &files, true).unwrap();
        assert_eq!((written, removed), (1, 1));
        assert!(!dir.join("src/Old").exists());
        assert!(dir.join("src/notes.txt").exists());
        assert_eq!(
            std::fs::read_to_string(dir.join("src/New/One.server.luau")).unwrap(),
            "print(1)"
        );
        assert_eq!(read_scripts(&dir).len(), 2);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn reads_git_status() {
        let text = "# branch.oid abc\n# branch.head main\n# branch.upstream origin/main\n# branch.ab +2 -1\n1 .M N... 100644 100644 100644 a b src/x.luau\n? new.txt\n";
        assert_eq!(parse_status(text), ("main".into(), 2, 2, 1));
    }

    #[test]
    fn scaffolds() {
        assert!(wally_toml("Some_User", "My.Game").contains("name = \"some-user/my-game\""));
        assert!(rokit_toml("7.5.1", Some("0.3.2")).contains("wally = \"UpliftGames/wally@0.3.2\""));
        assert!(readme("G", "G.rbxl", true, true).contains("rojo serve"));
    }

    #[test]
    fn git_round_trip() {
        if crate::tools::find_git(Path::new("/nonexistent")).is_none() {
            return;
        }
        let dir = temp("git");
        let remote = temp("git-remote");
        let log: Log = std::sync::Arc::new(|_| {});
        let exe = PathBuf::from("git");
        let bare = Git {
            exe: &exe,
            dir: &remote,
            token: None,
            log: &log,
        };
        bare.run(&["init", "-q", "--bare"]).unwrap();
        let git = Git {
            exe: &exe,
            dir: &dir,
            token: None,
            log: &log,
        };
        git.run(&["init", "-q", "-b", "main"]).unwrap();
        git.ensure_identity("me", "me@example.com");
        git.run(&["remote", "add", "origin", &remote.display().to_string()])
            .unwrap();
        std::fs::write(dir.join("a.txt"), "1").unwrap();
        assert!(git.commit_and_push("first").unwrap());
        std::fs::write(dir.join("a.txt"), "2").unwrap();
        assert_eq!(git.status().1, 1);
        assert!(git.commit_and_push("second").unwrap());
        assert!(!git.commit_and_push("nothing").unwrap());
        let (branch, changes, ahead, behind) = git.status();
        assert_eq!((branch.as_str(), changes, ahead, behind), ("main", 0, 0, 0));
        let _ = std::fs::remove_dir_all(dir);
        let _ = std::fs::remove_dir_all(remote);
    }
}
