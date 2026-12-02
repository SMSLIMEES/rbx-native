//! The command-line tools a project needs — Git, Rojo and Wally — found on
//! the computer, or downloaded once from their official GitHub releases
//! into `%LOCALAPPDATA%\RobloxExplorer\tools` (Git as MinGit, the portable
//! Git for Windows). Blocking: call off the UI thread.

use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};

use crate::github;
use crate::lang::t;
use crate::net::{self, Request};
use crate::proc::{command, system_tool};

/// Where a step's progress goes (the page's Output panel).
pub type Log = Arc<dyn Fn(String) + Send + Sync>;

/// A running child the user may cancel (the browser sign-in).
pub type Cancel = Arc<Mutex<Option<Child>>>;

pub const EXE: &str = if cfg!(windows) { ".exe" } else { "" };

pub struct Tools {
    pub dir: PathBuf,
    pub token: Option<String>,
    pub log: Log,
}

/// Whether `program --version` runs.
fn runs(program: &Path) -> bool {
    command(program)
        .arg("--version")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

/// `name` somewhere on `PATH`.
fn on_path(name: &str) -> Option<PathBuf> {
    let path = std::env::var_os("PATH")?;
    std::env::split_paths(&path)
        .map(|dir| dir.join(format!("{name}{EXE}")))
        .find(|candidate| candidate.is_file())
}

/// The first `name` (an exe) anywhere under `dir`.
fn find_exe(dir: &Path, name: &str) -> Option<PathBuf> {
    let wanted = format!("{name}{EXE}").to_lowercase();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else if path
                .file_name()
                .is_some_and(|n| n.to_string_lossy().to_lowercase() == wanted)
            {
                return Some(path);
            }
        }
    }
    None
}

/// Git already on the computer (Git for Windows, or one downloaded before).
pub fn find_git(tools: &Path) -> Option<PathBuf> {
    let mut candidates = Vec::new();
    candidates.extend(on_path("git"));
    for var in ["ProgramFiles", "ProgramW6432", "LOCALAPPDATA"] {
        if let Some(base) = std::env::var_os(var) {
            let base = PathBuf::from(base);
            candidates.push(base.join("Git").join("cmd").join("git.exe"));
            candidates.push(
                base.join("Programs")
                    .join("Git")
                    .join("cmd")
                    .join("git.exe"),
            );
        }
    }
    candidates.push(tools.join("mingit").join("cmd").join(format!("git{EXE}")));
    candidates
        .into_iter()
        .find(|path| path.is_file() && runs(path))
}

/// Whether Git Credential Manager (part of Git for Windows) is there: it
/// signs in to GitHub in the browser.
pub fn has_gcm(git: &Path) -> bool {
    command(git)
        .args(["credential-manager", "--version"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|status| status.success())
}

impl Tools {
    fn say(&self, line: String) {
        (self.log)(line);
    }

    /// Downloads release asset `pick` of `repo` and unpacks it into
    /// `tools/<into>`; returns the folder.
    fn install(
        &self,
        repo: &str,
        into: &str,
        pick: impl Fn(&str) -> bool,
    ) -> Result<PathBuf, String> {
        let (tag, assets) = github::latest_release(repo, self.token.as_deref())?;
        let (name, url) = assets
            .into_iter()
            .find(|(name, _)| pick(&name.to_lowercase()))
            .ok_or_else(|| {
                t(
                    &format!("В релизе {repo} {tag} нет сборки для Windows."),
                    &format!("Release {repo} {tag} has no Windows build."),
                )
            })?;
        self.say(t(
            &format!("Скачиваю {name} ({repo} {tag})…"),
            &format!("Downloading {name} ({repo} {tag})…"),
        ));
        let target = self.dir.join(into);
        let _ = std::fs::remove_dir_all(&target);
        std::fs::create_dir_all(&target).map_err(|e| e.to_string())?;
        let zip = self.dir.join(format!("{into}.zip"));
        let mut request = Request::new("GET", &url);
        request.output = Some(&zip);
        request.timeout = 900;
        let response = net::send(&request)?;
        if response.code != 200 {
            return Err(t(
                &format!("Не удалось скачать {name} (HTTP {}).", response.code),
                &format!("Couldn't download {name} (HTTP {}).", response.code),
            ));
        }
        // Windows' own tar (bsdtar) unpacks zip files.
        let output = command(system_tool("tar"))
            .arg("-xf")
            .arg(&zip)
            .arg("-C")
            .arg(&target)
            .output()
            .map_err(|e| e.to_string())?;
        let _ = std::fs::remove_file(&zip);
        if !output.status.success() {
            return Err(t(
                &format!(
                    "Не удалось распаковать {name}: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
                &format!(
                    "Couldn't unpack {name}: {}",
                    String::from_utf8_lossy(&output.stderr).trim()
                ),
            ));
        }
        let _ = std::fs::write(target.join("VERSION"), &tag);
        Ok(target)
    }

    /// Git: the computer's own, or MinGit downloaded for the app.
    pub fn git(&self) -> Result<PathBuf, String> {
        if let Some(git) = find_git(&self.dir) {
            return Ok(git);
        }
        if !cfg!(windows) {
            return Err("git not found".into());
        }
        self.say(t(
            "Git не найден — скачиваю портативный Git для Windows (MinGit).",
            "Git isn't installed — downloading portable Git for Windows (MinGit).",
        ));
        let dir = self.install("git-for-windows/git", "mingit", |name| {
            name.starts_with("mingit-")
                && name.ends_with("-64-bit.zip")
                && !name.contains("busybox")
        })?;
        let git = dir.join("cmd").join("git.exe");
        if git.is_file() {
            Ok(git)
        } else {
            Err(t("В MinGit нет git.exe.", "MinGit has no git.exe."))
        }
    }

    /// A tool from a GitHub release (`rojo`, `wally`), downloaded once.
    fn release_tool(
        &self,
        name: &str,
        repo: &str,
        pick: impl Fn(&str) -> bool,
    ) -> Result<PathBuf, String> {
        let local = self.dir.join(name);
        if let Some(exe) = find_exe(&local, name) {
            return Ok(exe);
        }
        if let Some(exe) = on_path(name).filter(|p| runs(p)) {
            return Ok(exe);
        }
        let dir = self.install(repo, name, pick)?;
        find_exe(&dir, name).ok_or_else(|| {
            t(
                &format!("В архиве нет {name}.exe."),
                &format!("The archive has no {name}.exe."),
            )
        })
    }

    pub fn rojo(&self) -> Result<PathBuf, String> {
        self.release_tool("rojo", "rojo-rbx/rojo", |name| {
            name.ends_with(".zip") && name.contains("windows") && name.contains("x86_64")
        })
    }

    pub fn wally(&self) -> Result<PathBuf, String> {
        self.release_tool("wally", "UpliftGames/wally", |name| {
            name.ends_with(".zip") && name.contains("win")
        })
    }
}

/// Git, with the GitHub token for `github.com` and no prompts (a missing
/// sign-in fails instead of waiting for a terminal that isn't there).
pub fn git_command(git: &Path, dir: &Path, token: Option<&str>) -> Command {
    let mut cmd = command(git);
    cmd.current_dir(dir)
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "never")
        .stdin(Stdio::null());
    let mut config: Vec<(String, String)> = vec![
        ("core.quotepath".into(), "false".into()),
        ("init.defaultBranch".into(), "main".into()),
    ];
    if let Some(token) = token.filter(|t| !t.is_empty()) {
        use base64::Engine as _;
        let basic =
            base64::engine::general_purpose::STANDARD.encode(format!("x-access-token:{token}"));
        config.push((
            "http.https://github.com/.extraheader".into(),
            format!("AUTHORIZATION: basic {basic}"),
        ));
    }
    cmd.env("GIT_CONFIG_COUNT", config.len().to_string());
    for (i, (key, value)) in config.iter().enumerate() {
        cmd.env(format!("GIT_CONFIG_KEY_{i}"), key);
        cmd.env(format!("GIT_CONFIG_VALUE_{i}"), value);
    }
    cmd
}

/// Runs `cmd`, logging what it prints; its standard output, or the error
/// with the last lines it printed.
pub fn run(mut cmd: Command, log: &Log, what: &str) -> Result<String, String> {
    let output = cmd
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .output()
        .map_err(|e| format!("{what}: {e}"))?;
    let stdout = String::from_utf8_lossy(&output.stdout).into_owned();
    let stderr = String::from_utf8_lossy(&output.stderr).into_owned();
    for line in stdout.lines().chain(stderr.lines()) {
        // Progress lines rewrite themselves with `\r`: keep the last state.
        let line = line.rsplit('\r').next().unwrap_or(line).trim_end();
        if !line.is_empty() {
            log(line.to_string());
        }
    }
    if output.status.success() {
        Ok(stdout)
    } else {
        let tail: Vec<&str> = stderr
            .lines()
            .chain(stdout.lines())
            .map(|l| l.rsplit('\r').next().unwrap_or(l).trim())
            .filter(|l| !l.is_empty())
            .collect();
        let start = tail.len().saturating_sub(3);
        Err(format!("{what}: {}", tail[start..].join(" ")))
    }
}

/// Signs in to GitHub through Git Credential Manager: it opens the
/// browser, and hands back a token. `cancel` holds the process meanwhile.
pub fn credential_fill(git: &Path, cancel: &Cancel) -> Result<(String, String), String> {
    let mut child = command(git)
        .args(["credential", "fill"])
        .env("GIT_TERMINAL_PROMPT", "0")
        .env("GCM_INTERACTIVE", "always")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(b"protocol=https\nhost=github.com\n\n");
    }
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    if let Ok(mut slot) = cancel.lock() {
        *slot = Some(child);
    }
    let mut username = String::new();
    let mut password = String::new();
    if let Some(stdout) = stdout {
        for line in BufReader::new(stdout).lines().map_while(Result::ok) {
            if let Some(v) = line.strip_prefix("username=") {
                username = v.to_string();
            } else if let Some(v) = line.strip_prefix("password=") {
                password = v.to_string();
            }
        }
    }
    let mut message = String::new();
    if let Some(mut stderr) = stderr {
        use std::io::Read;
        let _ = stderr.read_to_string(&mut message);
    }
    let status = cancel
        .lock()
        .ok()
        .and_then(|mut slot| slot.take())
        .and_then(|mut child| child.wait().ok());
    if password.is_empty() {
        let cancelled = status.is_none_or(|s| !s.success()) && message.trim().is_empty();
        return Err(if cancelled {
            t(
                "Вход в GitHub отменён.",
                "The GitHub sign-in was cancelled.",
            )
        } else {
            t(
                &format!("Git Credential Manager не выдал токен: {}", message.trim()),
                &format!("Git Credential Manager gave no token: {}", message.trim()),
            )
        });
    }
    Ok((username, password))
}

/// Tells Git Credential Manager whether the token it gave worked.
pub fn credential_verdict(git: &Path, username: &str, token: &str, good: bool) {
    let Ok(mut child) = command(git)
        .args(["credential", if good { "approve" } else { "reject" }])
        .env("GIT_TERMINAL_PROMPT", "0")
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
    else {
        return;
    };
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(
            format!("protocol=https\nhost=github.com\nusername={username}\npassword={token}\n\n")
                .as_bytes(),
        );
    }
    let _ = child.wait();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn runs_git_with_the_token_in_the_environment() {
        let dir = std::env::temp_dir();
        let cmd = git_command(Path::new("git"), &dir, Some("tok"));
        let envs: Vec<(String, String)> = cmd
            .get_envs()
            .filter_map(|(k, v)| Some((k.to_string_lossy().into(), v?.to_string_lossy().into())))
            .collect();
        assert!(envs.contains(&("GIT_CONFIG_COUNT".into(), "3".into())));
        assert!(envs.iter().any(|(k, v)| k == "GIT_CONFIG_VALUE_2"
            && v == "AUTHORIZATION: basic eC1hY2Nlc3MtdG9rZW46dG9r"));
        assert!(cmd.get_args().count() == 0);
    }

    #[test]
    fn logs_and_fails_with_the_last_lines() {
        let log: Log = Arc::new(|_| {});
        let mut cmd = command("sh");
        cmd.args(["-c", "echo one; echo two >&2; exit 3"]);
        let err = run(cmd, &log, "sh").unwrap_err();
        assert!(err.contains("two") && err.contains("one"), "{err}");
    }
}
