//! The GitHub side of the app, step by step: signing in, making a project
//! of a place (folder, repository, first push), cloning one, writing the
//! scripts back, committing, pulling. Each step is blocking and runs on its
//! own thread (`main.rs` hands the result back to the window).

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Map, Value};

use crate::github::{self, Account};
use crate::lang::t;
use crate::project::{self, Git, Layout, Project, PROJECT_FILE};
use crate::tools::{self, Cancel, Tools};

pub struct Ctx {
    pub tools: Tools,
    pub github: Option<Account>,
    pub cancel: Cancel,
}

impl Ctx {
    fn account(&self) -> Result<&Account, String> {
        self.github.as_ref().ok_or_else(|| {
            t(
                "Сначала войдите в GitHub (Настройки → GitHub).",
                "Sign in to GitHub first (Settings → GitHub).",
            )
        })
    }

    fn token(&self) -> Option<&str> {
        self.github.as_ref().map(|a| a.token.as_str())
    }

    fn git<'a>(&'a self, exe: &'a Path, dir: &'a Path) -> Git<'a> {
        Git {
            exe,
            dir,
            token: self.token(),
            log: &self.tools.log,
        }
    }

    fn say(&self, line: String) {
        (self.tools.log)(line);
    }
}

/// The browser sign-in, through Git Credential Manager.
pub fn sign_in_gcm(ctx: &Ctx) -> Result<Account, String> {
    let git = ctx.tools.git()?;
    if !tools::has_gcm(&git) {
        return Err(t(
            "Для входа через браузер нужен Git for Windows (в нём есть Git Credential Manager): установите его с git-scm.com или войдите личным токеном.",
            "Signing in through the browser needs Git for Windows (it has Git Credential Manager): install it from git-scm.com, or sign in with a personal token.",
        ));
    }
    ctx.say(t(
        "Открываю вход в GitHub в браузере…",
        "Opening the GitHub sign-in in the browser…",
    ));
    let (username, token) = tools::credential_fill(&git, &ctx.cancel)?;
    match github::user(&token) {
        Ok(mut account) => {
            tools::credential_verdict(&git, &username, &token, true);
            account.source = "gcm".into();
            Ok(account)
        }
        Err(error) => {
            tools::credential_verdict(&git, &username, &token, false);
            Err(error)
        }
    }
}

pub fn sign_in_token(token: &str) -> Result<Account, String> {
    let token = token.trim();
    if token.is_empty() {
        return Err(t("Вставьте токен.", "Paste a token."));
    }
    let mut account = github::user(token)?;
    account.source = "pat".into();
    Ok(account)
}

/// A repository name GitHub takes.
pub fn valid_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    let ok = !name.is_empty()
        && name.len() <= 100
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.'));
    if ok {
        Ok(name.to_string())
    } else {
        Err(t(
            "Название: латинские буквы, цифры, «-», «_» и «.», до 100 знаков.",
            "The name: Latin letters, digits, “-”, “_” and “.”, up to 100 characters.",
        ))
    }
}

fn is_empty_dir(dir: &Path) -> bool {
    std::fs::read_dir(dir).map_or(true, |mut entries| entries.next().is_none())
}

/// `rojo --version` → `7.5.1`.
fn tool_version(exe: &Path) -> Option<String> {
    let output = crate::proc::command(exe).arg("--version").output().ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    text.split_whitespace()
        .last()
        .map(|v| v.trim_start_matches('v').to_string())
        .filter(|v| v.chars().next().is_some_and(|c| c.is_ascii_digit()))
}

/// Writes `rokit.toml` with the versions of the tools the project uses.
fn write_rokit(ctx: &Ctx, dir: &Path, wally: bool) {
    let rojo = ctx.tools.rojo().ok().and_then(|exe| tool_version(&exe));
    let wally = if wally {
        ctx.tools.wally().ok().and_then(|exe| tool_version(&exe))
    } else {
        None
    };
    if let Some(rojo) = rojo {
        let _ = std::fs::write(
            dir.join("rokit.toml"),
            project::rokit_toml(&rojo, wally.as_deref()),
        );
    }
}

/// What the page sends to make or update a project.
pub struct Files<'a> {
    /// Script files: path → text.
    pub files: &'a Map<String, Value>,
    /// `default.project.json`, or empty (no Rojo).
    pub project_file: &'a str,
}

/// Makes a project of the open place: a folder in `root`, a GitHub
/// repository, the files, the first commit and push.
#[allow(clippy::too_many_arguments)]
pub fn create(
    ctx: &Ctx,
    root: &Path,
    name: &str,
    private: bool,
    wally: bool,
    universe: &str,
    place_id: &str,
    place: &[u8],
    files: Files,
) -> Result<Project, String> {
    let account = ctx.account()?.clone();
    let name = valid_name(name)?;
    let dir = root.join(&name);
    if dir.exists() && !is_empty_dir(&dir) {
        return Err(t(
            &format!("Папка {} уже есть и в ней что-то лежит. Выберите другое название или папку проектов.", dir.display()),
            &format!("The folder {} already exists and isn't empty. Pick another name or projects folder.", dir.display()),
        ));
    }
    let git = ctx.tools.git()?;
    ctx.say(t(
        &format!("Создаю репозиторий {}/{name} на GitHub…", account.login),
        &format!("Making the repository {}/{name} on GitHub…", account.login),
    ));
    let repo = github::create_repo(&account.token, &account.login, &name, private)?;
    let full = repo
        .get("full_name")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| format!("{}/{name}", account.login));
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let mut project = Project {
        dir: dir.clone(),
        name: name.clone(),
        place: format!("{}.rbxl", project::file_stem(&name)),
        layout: Layout::App,
        universe: universe.to_string(),
        place_id: place_id.to_string(),
        repo: full.clone(),
        ..Project::default()
    };
    let write = |rel: &str, bytes: &[u8]| -> Result<(), String> {
        let path = dir.join(rel);
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        std::fs::write(&path, bytes).map_err(|e| format!("{rel}: {e}"))
    };
    write(&project.place, place)?;
    project::write_files(&dir, files.files, true)?;
    let rojo = !files.project_file.is_empty();
    if rojo {
        write(PROJECT_FILE, files.project_file.as_bytes())?;
    }
    if wally {
        write(
            "wally.toml",
            project::wally_toml(&account.login, &name).as_bytes(),
        )?;
    }
    write(".gitignore", project::gitignore().as_bytes())?;
    write(".gitattributes", project::gitattributes().as_bytes())?;
    write(
        "README.md",
        project::readme(&name, &project.place, rojo, wally).as_bytes(),
    )?;
    project::write_marker(&project).map_err(|e| e.to_string())?;
    if rojo {
        write_rokit(ctx, &dir, wally);
    }
    let g = ctx.git(&git, &dir);
    g.run(&["init", "-q", "-b", "main"])?;
    g.ensure_identity(
        if account.name.is_empty() {
            &account.login
        } else {
            &account.name
        },
        &account.email(),
    );
    g.run(&["add", "-A"])?;
    let message = t(
        &format!("{name}: плейс и скрипты из RobloxExplorer"),
        &format!("{name}: the place and its scripts from RobloxExplorer"),
    );
    g.run(&["commit", "-q", "-m", &message])?;
    g.run(&[
        "remote",
        "add",
        "origin",
        &format!("https://github.com/{full}.git"),
    ])?;
    g.run(&["push", "-u", "origin", "main"])?;
    refresh(ctx, &git, &mut project);
    ctx.say(t(
        &format!("Готово: {}", github::web_url(&full)),
        &format!("Done: {}", github::web_url(&full)),
    ));
    Ok(project)
}

/// Puts the place (a version from Roblox) into an existing project of
/// this app and commits it.
pub fn adopt(
    ctx: &Ctx,
    dir: &Path,
    place: &[u8],
    files: Files,
    wally: bool,
) -> Result<Project, String> {
    let mut project = project::in_dir(dir).ok_or_else(|| {
        t(
            &format!("В папке {} нет проекта.", dir.display()),
            &format!("There's no project in {}.", dir.display()),
        )
    })?;
    let git = ctx.tools.git()?;
    std::fs::write(project.place_path(), place).map_err(|e| e.to_string())?;
    write_update(ctx, &project, files, wally)?;
    if let Some(account) = &ctx.github {
        ctx.git(&git, dir)
            .ensure_identity(&account.login, &account.email());
    }
    let message = t("Версия плейса из Roblox", "The place's version from Roblox");
    ctx.git(&git, dir).commit_and_push(&message)?;
    refresh(ctx, &git, &mut project);
    Ok(project)
}

/// Writes the scripts (and the Rojo file) of a sync.
fn write_update(
    ctx: &Ctx,
    project: &Project,
    files: Files,
    wally: bool,
) -> Result<(usize, usize), String> {
    let dir = &project.dir;
    let app = project.layout == Layout::App;
    if app && !files.project_file.is_empty() && project.rojo() {
        let path = dir.join(PROJECT_FILE);
        if std::fs::read_to_string(&path).ok().as_deref() != Some(files.project_file) {
            std::fs::write(&path, files.project_file).map_err(|e| e.to_string())?;
        }
    }
    if wally && !project.wally() {
        let owner = ctx.github.as_ref().map_or("me", |a| a.login.as_str());
        std::fs::write(
            dir.join("wally.toml"),
            project::wally_toml(owner, &project.name),
        )
        .map_err(|e| e.to_string())?;
        if project.rojo() {
            write_rokit(ctx, dir, true);
        }
        ctx.say(t(
            "Добавлен wally.toml: впишите пакеты в [dependencies] и нажмите «wally install».",
            "Added wally.toml: list packages under [dependencies] and press “wally install”.",
        ));
    }
    project::write_files(dir, files.files, app)
}

/// Writes the page's scripts into the project; with `commit`, commits and
/// pushes too. Returns a line for the log.
pub fn sync(
    ctx: &Ctx,
    project: &mut Project,
    files: Files,
    wally: bool,
    commit: Option<&str>,
) -> Result<String, String> {
    let (written, removed) = write_update(ctx, project, files, wally)?;
    let mut line = t(
        &format!("Скрипты записаны в папку проекта: изменено {written}, удалено {removed}."),
        &format!("Scripts written to the project folder: {written} changed, {removed} removed."),
    );
    let git = ctx.tools.git()?;
    if let Some(message) = commit {
        if let Some(account) = &ctx.github {
            ctx.git(&git, &project.dir)
                .ensure_identity(&account.login, &account.email());
        }
        if ctx.git(&git, &project.dir).commit_and_push(message)? {
            line.push(' ');
            line.push_str(&t(
                "Закоммичено и отправлено на GitHub.",
                "Committed and pushed to GitHub.",
            ));
        }
    }
    refresh(ctx, &git, project);
    Ok(line)
}

pub fn commit(ctx: &Ctx, project: &mut Project, message: &str) -> Result<bool, String> {
    let git = ctx.tools.git()?;
    if let Some(account) = &ctx.github {
        ctx.git(&git, &project.dir)
            .ensure_identity(&account.login, &account.email());
    }
    let made = ctx.git(&git, &project.dir).commit_and_push(message)?;
    refresh(ctx, &git, project);
    Ok(made)
}

/// Brings in the changes on GitHub (others', or from another computer).
pub fn pull(ctx: &Ctx, project: &mut Project) -> Result<(), String> {
    let git = ctx.tools.git()?;
    let g = ctx.git(&git, &project.dir);
    if let Err(error) = g.run(&["pull", "--rebase", "--autostash"]) {
        let _ = g.query(&["rebase", "--abort"]);
        return Err(error);
    }
    if project.layout == Layout::Rojo {
        project::build_place(&ctx.tools, project)?;
    }
    refresh(ctx, &git, project);
    Ok(())
}

/// Git's view of the project: branch, changes, ahead/behind, remote.
pub fn refresh(ctx: &Ctx, git: &Path, project: &mut Project) {
    let g = ctx.git(git, &project.dir);
    let (branch, changes, ahead, behind) = g.status();
    project.branch = branch;
    project.changes = changes;
    project.ahead = ahead;
    project.behind = behind;
    let remote = g.remote_repo();
    if !remote.is_empty() {
        project.repo = remote;
    }
}

pub fn refreshed(ctx: &Ctx, mut project: Project) -> Project {
    if let Some(git) = tools::find_git(&ctx.tools.dir) {
        let _ = ctx.git(&git, &project.dir).query(&["fetch", "-q"]);
        refresh(ctx, &git, &mut project);
    }
    project
}

/// Clones `full` (`owner/name`) into `root` and readies its place.
pub fn clone(ctx: &Ctx, root: &Path, full: &str) -> Result<Project, String> {
    let git = ctx.tools.git()?;
    let name = full.rsplit('/').next().unwrap_or(full).to_string();
    let dir = root.join(&name);
    if dir.join(".git").is_dir() {
        ctx.say(t(
            &format!("{} уже скачан — открываю его.", dir.display()),
            &format!("{} is already here — opening it.", dir.display()),
        ));
    } else {
        if dir.exists() && !is_empty_dir(&dir) {
            return Err(t(
                &format!("Папка {} уже есть и в ней что-то лежит.", dir.display()),
                &format!(
                    "The folder {} already exists and isn't empty.",
                    dir.display()
                ),
            ));
        }
        std::fs::create_dir_all(root).map_err(|e| e.to_string())?;
        let url = format!("https://github.com/{full}.git");
        let target = dir.display().to_string();
        ctx.git(&git, root).run(&["clone", &url, &target])?;
    }
    open_dir(ctx, &dir)
}

/// The project in `dir`, its place built if it has none yet.
pub fn open_dir(ctx: &Ctx, dir: &Path) -> Result<Project, String> {
    let mut project = project::in_dir(dir).ok_or_else(|| {
        t(
            "Здесь нет проекта: ни плейса RobloxExplorer, ни default.project.json для Rojo.",
            "There's no project here: neither a RobloxExplorer place nor a Rojo default.project.json.",
        )
    })?;
    let place = project.place_path();
    if project.layout == Layout::Rojo || !place.is_file() {
        if !project.rojo() {
            return Err(t(
                &format!("В проекте нет файла {}.", project.place),
                &format!("The project has no {}.", project.place),
            ));
        }
        project::build_place(&ctx.tools, &project)?;
    }
    if let Some(git) = tools::find_git(&ctx.tools.dir) {
        refresh(ctx, &git, &mut project);
    }
    Ok(project)
}

/// The project's script files for the page: `{ layout, files, sourcemap }`.
pub fn read(ctx: &Ctx, project: &Project) -> Result<Value, String> {
    if project.layout == Layout::App {
        return Ok(json!({ "layout": "app", "files": project::read_scripts(&project.dir) }));
    }
    let map = project::sourcemap(&ctx.tools, &project.dir)?;
    let mut files = Map::new();
    let mut stack = vec![&map];
    while let Some(node) = stack.pop() {
        for path in node
            .get("filePaths")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
        {
            let lower = path.to_lowercase();
            if lower.ends_with(".lua") || lower.ends_with(".luau") {
                let rel = path.replace('\\', "/");
                let rel = rel.trim_start_matches("./").to_string();
                if let Ok(bytes) = std::fs::read(project.dir.join(&rel)) {
                    files.insert(rel, json!(String::from_utf8_lossy(&bytes)));
                }
            }
        }
        if let Some(children) = node.get("children").and_then(Value::as_array) {
            stack.extend(children);
        }
    }
    Ok(json!({ "layout": "rojo", "files": files, "sourcemap": map }))
}

/// `wally install`.
pub fn wally_install(ctx: &Ctx, dir: &Path) -> Result<(), String> {
    let wally = ctx.tools.wally()?;
    let mut cmd = crate::proc::command(&wally);
    cmd.current_dir(dir).arg("install");
    ctx.say("> wally install".into());
    tools::run(cmd, &ctx.tools.log, "wally install").map(|_| ())
}

/// `rojo serve`, started (the caller keeps the child).
pub fn serve(ctx: &Ctx, dir: &Path, port: u16) -> Result<Command, String> {
    let rojo = ctx.tools.rojo()?;
    let mut cmd = crate::proc::command(&rojo);
    cmd.current_dir(dir)
        .args(["serve", PROJECT_FILE, "--port", &port.to_string()]);
    Ok(cmd)
}

/// The default folder for projects: `Documents\Roblox Projects`.
pub fn default_root() -> PathBuf {
    std::env::var_os("USERPROFILE")
        .or_else(|| std::env::var_os("HOME"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("Documents")
        .join("Roblox Projects")
}

/// A projects folder the user typed or pasted: Explorer's "Copy as path"
/// quotes, `%VAR%` and `~` are fine; it has to be a full path
/// (`D:\\Games`, `\\\\server\\share`).
pub fn parse_root(text: &str) -> Result<PathBuf, String> {
    let text = text.trim().trim_matches('"').trim();
    let mut out = String::new();
    let mut rest = text;
    if let Some(after) = rest.strip_prefix('~') {
        if after.is_empty() || after.starts_with(['\\', '/']) {
            out.push_str(&std::env::var("USERPROFILE").unwrap_or_default());
            rest = after;
        }
    }
    while let Some(start) = rest.find('%') {
        let Some(len) = rest[start + 1..].find('%') else {
            break;
        };
        let var = &rest[start + 1..start + 1 + len];
        match std::env::var(var) {
            Ok(value) if !var.is_empty() => {
                out.push_str(&rest[..start]);
                out.push_str(&value);
            }
            _ => out.push_str(&rest[..start + len + 2]),
        }
        rest = &rest[start + len + 2..];
    }
    out.push_str(rest);
    let bytes = out.as_bytes();
    let drive = bytes.len() >= 3
        && bytes[0].is_ascii_alphabetic()
        && bytes[1] == b':'
        && matches!(bytes[2], b'\\' | b'/');
    let unc = out.starts_with("\\\\") && out.len() > 2;
    let body = if drive { &out[2..] } else { out.as_str() };
    let bad = body
        .chars()
        .any(|c| matches!(c, '<' | '>' | '"' | '|' | '?' | '*' | ':') || c < ' ');
    if !(drive || unc) || bad {
        return Err(t(
            &format!("«{text}» — не похоже на папку. Укажите полный путь, например D:\\Roblox, или выберите папку кнопкой."),
            &format!("“{text}” doesn't look like a folder. Give a full path such as D:\\Roblox, or pick one with the button."),
        ));
    }
    let keep = if drive { 3 } else { 2 };
    let trimmed = out.trim_end_matches(['\\', '/']);
    Ok(PathBuf::from(if trimmed.len() < keep {
        &out[..keep]
    } else {
        trimmed
    }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_typed_roots() {
        let ok = |s: &str| parse_root(s).unwrap().display().to_string();
        assert_eq!(ok(r#" "D:\Games\Roblox\" "#), r"D:\Games\Roblox");
        assert_eq!(ok(r"C:\"), r"C:\");
        assert_eq!(ok(r"\\nas\share\x"), r"\\nas\share\x");
        std::env::set_var("RBXT_DIR", r"E:\Work");
        assert_eq!(ok(r"%RBXT_DIR%\Roblox"), r"E:\Work\Roblox");
        assert_eq!(ok(r"D:\100%done"), r"D:\100%done");
        assert!(parse_root("Games").is_err());
        assert!(parse_root(r"D:\a?b").is_err());
        assert!(parse_root(r"D:\a:b").is_err());
        assert!(parse_root("").is_err());
    }

    #[test]
    fn validates_names() {
        assert_eq!(valid_name(" My-Game_1.0 ").unwrap(), "My-Game_1.0");
        assert!(valid_name("Моя игра").is_err());
        assert!(valid_name("..").is_err());
        assert!(valid_name("").is_err());
    }
}
