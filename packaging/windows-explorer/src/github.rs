//! GitHub: the signed-in account (a token from Git Credential Manager's
//! browser sign-in, or a personal access token pasted in) and the REST
//! calls the projects need. Blocking: call off the UI thread.

use std::path::{Path, PathBuf};

use serde_json::{json, Value};

use crate::lang::t;
use crate::net::{self, Request, Response};
use crate::vault;

const API: &str = "https://api.github.com";

#[derive(Clone, Debug, Default)]
pub struct Account {
    pub token: String,
    /// `"gcm"` (browser sign-in) or `"pat"` (a pasted token).
    pub source: String,
    pub login: String,
    pub name: String,
    pub id: String,
}

impl Account {
    /// The address commits made here carry when Git has none set: GitHub's
    /// private no-reply one for this user.
    pub fn email(&self) -> String {
        format!("{}+{}@users.noreply.github.com", self.id, self.login)
    }

    pub fn load(file: &Path) -> Option<Account> {
        let value: Value = serde_json::from_str(&vault::load(file)?).ok()?;
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let account = Account {
            token: text("token"),
            source: text("source"),
            login: text("login"),
            name: text("name"),
            id: text("id"),
        };
        (!account.token.is_empty()).then_some(account)
    }

    pub fn save(&self, file: &Path) {
        let value = json!({
            "token": self.token, "source": self.source,
            "login": self.login, "name": self.name, "id": self.id,
        });
        vault::save(file, &value.to_string());
    }
}

pub fn account_file(config: Option<&PathBuf>) -> Option<PathBuf> {
    config.map(|dir| dir.join("github.bin"))
}

fn request<'a>(method: &'a str, url: &'a str, token: Option<&str>) -> Request<'a> {
    let mut request = Request::new(method, url)
        .header("Accept", "application/vnd.github+json")
        .header("X-GitHub-Api-Version", "2022-11-28");
    if let Some(token) = token.filter(|t| !t.is_empty()) {
        request = request.header("Authorization", &format!("Bearer {token}"));
    }
    request.timeout = 60;
    request
}

pub fn call(
    method: &str,
    path: &str,
    token: Option<&str>,
    body: Option<&Value>,
) -> Result<Response, String> {
    let url = if path.starts_with("https://") {
        path.to_string()
    } else {
        format!("{API}{path}")
    };
    let text = body.map(Value::to_string);
    let mut req = request(method, &url, token);
    if let Some(text) = &text {
        req = req.body(text.as_bytes(), "application/json");
    }
    net::send(&req).map_err(|message| {
        message.replace(
            &t("Нет связи с сервером", "Can't reach the server"),
            &t("Нет связи с GitHub", "Can't reach GitHub"),
        )
    })
}

/// GitHub's own words about a failed call.
pub fn detail(response: &Response) -> String {
    let json = response.json();
    let mut message = json
        .get("message")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if let Some(first) = json
        .get("errors")
        .and_then(|e| e.get(0))
        .and_then(|e| e.get("message"))
        .and_then(Value::as_str)
    {
        message = format!("{message}: {first}");
    }
    if message.is_empty() {
        format!("HTTP {}", response.code)
    } else {
        format!("{message} (HTTP {})", response.code)
    }
}

fn signed_out() -> String {
    t(
        "GitHub не принял вход — войдите снова (Настройки → GitHub).",
        "GitHub didn't accept the sign-in — sign in again (Settings → GitHub).",
    )
}

/// Who `token` belongs to.
pub fn user(token: &str) -> Result<Account, String> {
    let response = call("GET", "/user", Some(token), None)?;
    match response.code {
        200 => {}
        401 | 403 => return Err(signed_out()),
        _ => return Err(detail(&response)),
    }
    let json = response.json();
    let login = json
        .get("login")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    if login.is_empty() {
        return Err(t(
            "GitHub не сообщил имя пользователя.",
            "GitHub didn't say whose account this is.",
        ));
    }
    Ok(Account {
        token: token.to_string(),
        source: String::new(),
        name: json
            .get("name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string(),
        id: json.get("id").map(|v| v.to_string()).unwrap_or_default(),
        login,
    })
}

/// A repository of `owner`, if there is one (and the token sees it).
pub fn repo(token: &str, owner: &str, name: &str) -> Result<Option<Value>, String> {
    let response = call("GET", &format!("/repos/{owner}/{name}"), Some(token), None)?;
    match response.code {
        200 => Ok(Some(response.json())),
        404 => Ok(None),
        401 => Err(signed_out()),
        _ => Err(detail(&response)),
    }
}

/// Makes `name` in the user's account; an empty repository of that name
/// that is already there is used as it is.
pub fn create_repo(token: &str, owner: &str, name: &str, private: bool) -> Result<Value, String> {
    let body = json!({
        "name": name,
        "private": private,
        "description": t("Плейс Roblox (Rojo), сделан в RobloxExplorer", "A Roblox place (Rojo), made with RobloxExplorer"),
        "auto_init": false,
        "has_wiki": false,
    });
    let response = call("POST", "/user/repos", Some(token), Some(&body))?;
    match response.code {
        201 => Ok(response.json()),
        401 => Err(signed_out()),
        403 => Err(t(
            &format!("GitHub не дал создать репозиторий: {}. Токену нужно право repo.", detail(&response)),
            &format!("GitHub didn't allow making the repository: {}. The token needs the repo scope.", detail(&response)),
        )),
        422 => match repo(token, owner, name)? {
            Some(existing) if existing.get("size").and_then(Value::as_u64) == Some(0) => Ok(existing),
            Some(_) => Err(t(
                &format!("У вас уже есть репозиторий {owner}/{name}, и он не пустой. Выберите другое название или откройте его через «Клонировать с GitHub»."),
                &format!("You already have a repository {owner}/{name}, and it isn't empty. Pick another name or open it with “Clone from GitHub”."),
            )),
            None => Err(detail(&response)),
        },
        _ => Err(detail(&response)),
    }
}

/// The user's repositories, recently pushed first.
pub fn repos(token: &str) -> Result<Vec<Value>, String> {
    let mut out = Vec::new();
    for page in 1..=3 {
        let response = call(
            "GET",
            &format!("/user/repos?per_page=100&sort=pushed&page={page}&affiliation=owner,collaborator,organization_member"),
            Some(token),
            None,
        )?;
        match response.code {
            200 => {}
            401 => return Err(signed_out()),
            _ => return Err(detail(&response)),
        }
        let list = response.json().as_array().cloned().unwrap_or_default();
        let done = list.len() < 100;
        out.extend(list.into_iter().map(|repo| {
            json!({
                "full": repo.get("full_name").cloned().unwrap_or(json!("")),
                "name": repo.get("name").cloned().unwrap_or(json!("")),
                "private": repo.get("private").cloned().unwrap_or(json!(false)),
                "description": repo.get("description").cloned().unwrap_or(json!("")),
                "url": repo.get("html_url").cloned().unwrap_or(json!("")),
                "pushed": repo.get("pushed_at").cloned().unwrap_or(json!("")),
            })
        }));
        if done {
            break;
        }
    }
    Ok(out)
}

/// The newest release of `repo` (`owner/name`): its tag and assets.
pub fn latest_release(
    repo: &str,
    token: Option<&str>,
) -> Result<(String, Vec<(String, String)>), String> {
    let response = call(
        "GET",
        &format!("/repos/{repo}/releases/latest"),
        token,
        None,
    )?;
    if response.code != 200 {
        return Err(t(
            &format!(
                "Не удалось узнать последнюю версию {repo}: {}",
                detail(&response)
            ),
            &format!(
                "Couldn't find the latest version of {repo}: {}",
                detail(&response)
            ),
        ));
    }
    let json = response.json();
    let tag = json
        .get("tag_name")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string();
    let assets = json
        .get("assets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| {
            Some((
                a.get("name")?.as_str()?.to_string(),
                a.get("browser_download_url")?.as_str()?.to_string(),
            ))
        })
        .collect();
    Ok((tag, assets))
}

/// `https://github.com/owner/name` from `owner/name`.
pub fn web_url(full: &str) -> String {
    format!("https://github.com/{full}")
}

/// The `owner/name` of a GitHub remote URL (https or ssh), if it is one.
pub fn full_name(remote: &str) -> Option<String> {
    let remote = remote.trim();
    let rest = remote
        .strip_prefix("https://github.com/")
        .or_else(|| remote.strip_prefix("http://github.com/"))
        .or_else(|| remote.strip_prefix("git@github.com:"))
        .or_else(|| remote.strip_prefix("ssh://git@github.com/"))?;
    let rest = rest.trim_end_matches('/');
    let rest = rest.strip_suffix(".git").unwrap_or(rest);
    let mut parts = rest.split('/');
    let (owner, name) = (parts.next()?, parts.next()?);
    (!owner.is_empty() && !name.is_empty()).then(|| format!("{owner}/{name}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_remotes() {
        assert_eq!(
            full_name("https://github.com/a/b.git").as_deref(),
            Some("a/b")
        );
        assert_eq!(
            full_name("git@github.com:a/b.git\n").as_deref(),
            Some("a/b")
        );
        assert_eq!(full_name("https://gitlab.com/a/b"), None);
    }

    #[test]
    fn keeps_the_account_sealed() {
        let dir = std::env::temp_dir().join(format!("gh-test-{}", std::process::id()));
        let file = dir.join("github.bin");
        let account = Account {
            token: "gho_x".into(),
            source: "gcm".into(),
            login: "me".into(),
            name: "Me".into(),
            id: "42".into(),
        };
        account.save(&file);
        let back = Account::load(&file).unwrap();
        assert_eq!(back.login, "me");
        assert_eq!(back.email(), "42+me@users.noreply.github.com");
        let _ = std::fs::remove_dir_all(dir);
    }
}
