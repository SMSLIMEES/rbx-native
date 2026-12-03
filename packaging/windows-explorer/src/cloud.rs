//! The Roblox accounts on this computer and what the page sees of them —
//! the Windows twin of the Android app's `Accounts.kt` and the cloud half
//! of its `MainActivity.kt`.
//!
//! Each account is an Open Cloud API key (`"key"`) or a signed-in
//! session's `.ROBLOSECURITY` cookie (`"cookie"`), plus what the app last
//! learned about it (`summary`), the games added by hand (`extra`) and, for
//! a sign-in, an API key of its own (`key`, for saving without
//! publishing). The whole list is one DPAPI-sealed file
//! (`%APPDATA%\RobloxExplorer\accounts.bin`); which one is active is a
//! plain file next to it.

use std::collections::HashSet;
use std::path::PathBuf;

use serde_json::{json, Value};

use crate::lang::t;
use crate::roblox::{CloudError, Found, Result, Roblox, Universe};
use crate::vault;

pub const KIND_KEY: &str = "key";
pub const KIND_COOKIE: &str = "cookie";

#[derive(Clone, Debug)]
pub struct Account {
    pub id: String,
    pub kind: String,
    pub secret: String,
    pub summary: Value,
    pub extra: Vec<String>,
    pub key: String,
    /// What `key` may do: `name`, `all`, `universes`.
    pub key_info: Value,
}

impl Account {
    pub fn is_cookie(&self) -> bool {
        self.kind == KIND_COOKIE
    }

    pub fn key_covers(&self, universe: &str) -> bool {
        if self.key.is_empty() {
            return false;
        }
        if self
            .key_info
            .get("all")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return true;
        }
        self.key_info
            .get("universes")
            .and_then(Value::as_array)
            .is_some_and(|list| list.iter().any(|id| id.as_str() == Some(universe)))
    }

    /// "Builder (@builderman)" for the account menu.
    pub fn label(&self) -> String {
        let Some(user) = self.summary.get("user").filter(|u| u.is_object()) else {
            return if self.is_cookie() {
                t("Аккаунт Roblox", "Roblox account")
            } else {
                t("API-ключ", "API key")
            };
        };
        let text = |key: &str| user.get(key).and_then(Value::as_str).unwrap_or_default();
        let (name, display) = (text("name"), text("displayName"));
        if !display.is_empty() && display != name {
            format!("{display} (@{name})")
        } else if !name.is_empty() {
            format!("@{name}")
        } else {
            format!("ID {}", text("id"))
        }
    }

    pub fn user_id(&self) -> String {
        self.summary
            .get("user")
            .and_then(|u| u.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string()
    }

    fn to_json(&self) -> Value {
        json!({
            "id": self.id, "kind": self.kind, "secret": self.secret,
            "summary": self.summary, "extra": self.extra,
            "key": self.key, "keyInfo": self.key_info,
        })
    }

    fn from_json(value: &Value) -> Option<Account> {
        let text = |key: &str| {
            value
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string()
        };
        let id = text("id");
        let secret = text("secret");
        if id.is_empty() || secret.is_empty() {
            return None;
        }
        let kind = match text("kind").as_str() {
            "" => KIND_KEY.to_string(),
            kind => kind.to_string(),
        };
        Some(Account {
            id,
            kind,
            secret,
            summary: value.get("summary").cloned().unwrap_or_else(|| json!({})),
            extra: value
                .get("extra")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect(),
            key: text("key"),
            key_info: value.get("keyInfo").cloned().unwrap_or_else(|| json!({})),
        })
    }
}

/// A new account's id.
fn new_id() -> String {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    format!("{:x}-{:x}", nanos, std::process::id())
}

#[derive(Default)]
pub struct Accounts {
    file: Option<PathBuf>,
    active_file: Option<PathBuf>,
    pub list: Vec<Account>,
    active: Option<String>,
}

impl Accounts {
    pub fn load(dir: Option<&PathBuf>) -> Accounts {
        let file = dir.map(|d| d.join("accounts.bin"));
        let active_file = dir.map(|d| d.join("accounts-active.txt"));
        let list = file
            .as_ref()
            .and_then(|f| vault::load(f))
            .and_then(|text| serde_json::from_str::<Vec<Value>>(&text).ok())
            .unwrap_or_default()
            .iter()
            .filter_map(Account::from_json)
            .collect();
        let active = active_file
            .as_ref()
            .and_then(|f| std::fs::read_to_string(f).ok())
            .map(|s| s.trim().to_string());
        Accounts {
            file,
            active_file,
            list,
            active,
        }
    }

    pub fn active(&self) -> Option<&Account> {
        self.list
            .iter()
            .find(|a| Some(&a.id) == self.active.as_ref())
            .or_else(|| self.list.first())
    }

    pub fn find_mut(&mut self, id: &str) -> Option<&mut Account> {
        self.list.iter_mut().find(|a| a.id == id)
    }

    pub fn set_active(&mut self, id: &str) {
        if self.list.iter().any(|a| a.id == id) {
            self.active = Some(id.to_string());
            if let Some(file) = &self.active_file {
                let _ = std::fs::write(file, id);
            }
        }
    }

    /// Adds an account (or replaces the stored one of the same Roblox user
    /// and kind, keeping its added games and key) and makes it active.
    pub fn add(&mut self, kind: &str, secret: &str, summary: Value) {
        let user = summary
            .get("user")
            .and_then(|u| u.get("id"))
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        let old = self
            .list
            .iter()
            .position(|a| a.kind == kind && !user.is_empty() && a.user_id() == user);
        let account = Account {
            id: old.map_or_else(new_id, |i| self.list[i].id.clone()),
            kind: kind.to_string(),
            secret: secret.to_string(),
            summary,
            extra: old.map(|i| self.list[i].extra.clone()).unwrap_or_default(),
            key: old.map(|i| self.list[i].key.clone()).unwrap_or_default(),
            key_info: old.map_or_else(|| json!({}), |i| self.list[i].key_info.clone()),
        };
        let id = account.id.clone();
        match old {
            Some(i) => self.list[i] = account,
            None => self.list.push(account),
        }
        self.save();
        self.set_active(&id);
    }

    pub fn remove(&mut self, id: &str) {
        self.list.retain(|a| a.id != id);
        self.save();
        if self.active.as_deref() == Some(id) {
            if let Some(first) = self.list.first().map(|a| a.id.clone()) {
                self.set_active(&first);
            } else {
                self.active = None;
                if let Some(file) = &self.active_file {
                    let _ = std::fs::remove_file(file);
                }
            }
        }
    }

    pub fn save(&self) {
        let Some(file) = &self.file else {
            return;
        };
        if self.list.is_empty() {
            vault::clear(file);
        } else {
            let list: Vec<Value> = self.list.iter().map(Account::to_json).collect();
            vault::save(file, &Value::Array(list).to_string());
        }
    }
}

/// The accounts and the network task's state.
#[derive(Default)]
pub struct Cloud {
    pub accounts: Accounts,
    pub busy: bool,
    pub error: String,
}

impl Cloud {
    /// The page's view; see `crates/rbx_explorer/src/cloud.rs`.
    pub fn state_json(&self) -> String {
        let current = self.accounts.active();
        let list: Vec<Value> = self
            .accounts
            .list
            .iter()
            .map(|a| {
                json!({
                    "id": a.id, "kind": a.kind, "label": a.label(),
                    "active": Some(&a.id) == current.map(|c| &c.id),
                })
            })
            .collect();
        let mut summary = current
            .map(|a| a.summary.clone())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        if let (Some(account), Some(map)) = (current, summary.as_object_mut()) {
            if account.is_cookie() {
                map.insert("hasKey".into(), json!(!account.key.is_empty()));
                map.insert(
                    "keyName".into(),
                    account.key_info.get("name").cloned().unwrap_or(json!("")),
                );
                map.insert(
                    "keyAll".into(),
                    account.key_info.get("all").cloned().unwrap_or(json!(false)),
                );
                map.insert(
                    "keyUniverses".into(),
                    account
                        .key_info
                        .get("universes")
                        .cloned()
                        .unwrap_or(json!([])),
                );
            }
        }
        if let Some(map) = summary.as_object_mut() {
            map.insert("available".into(), json!(true));
            map.insert("connected".into(), json!(current.is_some()));
            map.insert(
                "kind".into(),
                json!(current.map(|a| a.kind.clone()).unwrap_or_default()),
            );
            map.insert("accounts".into(), Value::Array(list));
            map.insert("busy".into(), json!(self.busy));
            map.insert("error".into(), json!(self.error));
        }
        summary.to_string()
    }
}

// ---- the blocking work (network threads) -----------------------------------

fn universe_json(universe: &Universe, section: &str, creator: &str) -> Value {
    let places: Vec<Value> = universe
        .places
        .iter()
        .map(|p| json!({ "id": p.id, "name": p.name, "root": p.root }))
        .collect();
    json!({
        "id": universe.id, "name": universe.name, "places": places,
        "section": section, "creator": creator,
    })
}

/// What API key `key` may do and what it can see.
pub fn summarize_key(key: &str, extra: &[String]) -> Result<Value> {
    let cloud = Roblox::new(key, false);
    let info = cloud.introspect()?;
    let user = cloud.user(&info.user_id);
    let mut ids: Vec<String> = Vec::new();
    let mut seen = HashSet::new();
    let mut push = |id: String| {
        if seen.insert(id.clone()) {
            ids.push(id);
        }
    };
    info.universes.iter().cloned().for_each(&mut push);
    extra.iter().cloned().for_each(&mut push);
    if info.all_universes {
        cloud
            .public_games(&info.user_id)
            .into_iter()
            .for_each(&mut push);
        cloud
            .group_games(&info.user_id)
            .into_iter()
            .for_each(&mut push);
    }
    let universes: Vec<Value> = cloud
        .universes(&ids)
        .iter()
        .map(|u| universe_json(u, "", ""))
        .collect();
    Ok(json!({
        "keyName": info.name,
        "keyAll": info.all_universes,
        "canDownload": info.can_download,
        "canPublish": info.can_publish,
        "user": user.map(|u| json!({ "id": u.id, "name": u.name, "displayName": u.display_name })),
        "universes": universes,
    }))
}

/// The places of each found game, a few requests at a time.
fn with_places(secret: &str, cookie: bool, found: &[Found]) -> Vec<Universe> {
    let mut out = Vec::with_capacity(found.len());
    for chunk in found.chunks(6) {
        let places: Vec<_> = std::thread::scope(|scope| {
            let handles: Vec<_> = chunk
                .iter()
                .map(|game| scope.spawn(move || Roblox::new(secret, cookie).places_of(game)))
                .collect();
            handles
                .into_iter()
                .map(|h| h.join().unwrap_or_default())
                .collect()
        });
        for (game, places) in chunk.iter().zip(places) {
            out.push(Universe {
                id: game.id.clone(),
                name: game.name.clone(),
                places,
            });
        }
    }
    out
}

/// Games by creator, falling back to the older develop API.
fn games(cloud: &Roblox, kind: &str, id: &str, archived: bool) -> Result<Vec<Found>> {
    match cloud.search(kind, id, archived) {
        Ok(found) => Ok(found),
        Err(error) => {
            let owner = match kind {
                "User" => "user".to_string(),
                "Group" => format!("groups/{id}"),
                _ => return Err(error),
            };
            cloud.legacy_universes(&owner, archived)
        }
    }
}

/// Everything a signed-in session can see.
pub fn summarize_cookie(cookie: &str, extra: &[String]) -> Result<Value> {
    let cloud = Roblox::new(cookie, true);
    let user = cloud.authenticated()?;
    let mut seen = HashSet::new();
    let mut universes = Vec::new();
    let mut add = |found: Vec<Found>, section: &str, show_creator: bool| {
        let fresh: Vec<Found> = found
            .into_iter()
            .filter(|f| seen.insert(f.id.clone()))
            .collect();
        for (universe, game) in with_places(cookie, true, &fresh).iter().zip(&fresh) {
            let creator = if show_creator {
                game.creator.as_str()
            } else {
                ""
            };
            universes.push(universe_json(universe, section, creator));
        }
    };
    add(games(&cloud, "User", &user.id, false)?, "own", false);
    add(
        cloud.search("Team", &user.id, false).unwrap_or_default(),
        "shared",
        true,
    );
    add(
        games(&cloud, "User", &user.id, true).unwrap_or_default(),
        "archived",
        false,
    );
    add(
        cloud.search("Team", &user.id, true).unwrap_or_default(),
        "archived",
        true,
    );
    let added: Vec<String> = extra
        .iter()
        .filter(|id| !seen.contains(*id))
        .cloned()
        .collect();
    for universe in cloud.universes(&added) {
        universes.push(universe_json(&universe, "shared", ""));
    }
    let groups: Vec<Value> = cloud
        .manageable_groups()
        .into_iter()
        .map(|g| json!({ "id": g.id, "name": g.name, "loaded": false, "universes": [] }))
        .collect();
    Ok(json!({
        "keyName": "",
        "canDownload": true,
        "canPublish": true,
        "user": { "id": user.id, "name": user.name, "displayName": user.display_name },
        "universes": universes,
        "groups": groups,
    }))
}

pub fn summarize(account: &Account) -> Result<Value> {
    if account.is_cookie() {
        summarize_cookie(&account.secret, &account.extra)
    } else {
        summarize_key(&account.secret, &account.extra)
    }
}

/// A refreshed summary keeps the groups the user had opened.
pub fn keep_loaded_groups(old: &Value, fresh: &mut Value) {
    let Some(old_groups) = old.get("groups").and_then(Value::as_array) else {
        return;
    };
    let Some(groups) = fresh.get_mut("groups").and_then(Value::as_array_mut) else {
        return;
    };
    for group in groups {
        let id = group.get("id").cloned();
        if let Some(before) = old_groups.iter().find(|g| {
            g.get("id") == id.as_ref() && g.get("loaded").and_then(Value::as_bool) == Some(true)
        }) {
            group["loaded"] = json!(true);
            group["universes"] = before.get("universes").cloned().unwrap_or(json!([]));
        }
    }
}

/// The games of group `id`, live then archived.
pub fn group_universes(cookie: &str, id: &str) -> Result<Vec<Value>> {
    let cloud = Roblox::new(cookie, true);
    let live = games(&cloud, "Group", id, false)?;
    let mut list: Vec<Value> = with_places(cookie, true, &live)
        .iter()
        .map(|u| universe_json(u, "own", ""))
        .collect();
    let archived: Vec<Found> = games(&cloud, "Group", id, true)
        .unwrap_or_default()
        .into_iter()
        .filter(|g| live.iter().all(|l| l.id != g.id))
        .collect();
    list.extend(
        with_places(cookie, true, &archived)
            .iter()
            .map(|u| universe_json(u, "archived", "")),
    );
    Ok(list)
}

/// Checks a key a sign-in wants as its own; returns its `keyInfo`.
pub fn check_attached_key(account: &Account, key: &str) -> Result<Value> {
    let info = Roblox::new(key, false).introspect()?;
    if !info.can_publish {
        return Err(CloudError::new(t(
            "У ключа нет разрешения universe-places → Write. Добавьте его ключу в Creator Dashboard.",
            "The key lacks the universe-places → Write permission. Add it to the key in Creator Dashboard.",
        )));
    }
    let owner = account.user_id();
    if !info.user_id.is_empty() && !owner.is_empty() && info.user_id != owner {
        let label = account.label();
        return Err(CloudError::new(t(
            &format!("Этот ключ создан другим аккаунтом Roblox (ID {}). Создайте ключ, войдя в {label}.", info.user_id),
            &format!("This key was made by another Roblox account (ID {}). Make a key while signed in as {label}.", info.user_id),
        )));
    }
    Ok(json!({ "name": info.name, "all": info.all_universes, "universes": info.universes }))
}

#[allow(clippy::too_many_arguments)]
/// Uploads `bytes` to the place, then gives the new version its notes.
/// Returns the version, or the failure, and why the notes didn't stick.
pub fn upload(
    account: &Account,
    universe: &str,
    place: &str,
    bytes: &[u8],
    xml: bool,
    publish: bool,
    title: &str,
    notes: &str,
) -> (Result<i64>, String) {
    let cloud = Roblox::new(&account.secret, account.is_cookie());
    let result = if account.is_cookie() && account.key_covers(universe) {
        match Roblox::new(&account.key, false).upload(universe, place, bytes, xml, publish) {
            Err(error) if publish && matches!(error.code, 401 | 403 | 404) => {
                cloud.upload(universe, place, bytes, xml, true)
            }
            other => other,
        }
    } else if account.is_cookie() && !publish {
        Err(CloudError::new(if account.key.is_empty() {
            t(
                "Сохранять без публикации можно только с API-ключом: добавьте ключ к этому аккаунту.",
                "Saving without publishing needs an API key: add one to this account.",
            )
        } else {
            t(
                "API-ключ этого аккаунта не даёт доступа к этой игре. Добавьте её в разрешение universe-places ключа или снимите «Restrict by Experience».",
                "This account's API key has no access to this game. Add it to the key's universe-places permission or turn off “Restrict by Experience”.",
            )
        }))
    } else {
        cloud.upload(universe, place, bytes, xml, publish)
    };
    let Ok(version) = result else {
        return (result, String::new());
    };
    if title.trim().is_empty() && notes.trim().is_empty() {
        return (Ok(version), String::new());
    }
    match cloud.save_notes(place, version, title.trim(), notes.trim()) {
        Ok(number) => (Ok(number), String::new()),
        Err(error) => (Ok(version), error.message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_accounts_sealed_and_reports_state() {
        let dir = std::env::temp_dir().join(format!("accounts-test-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let mut accounts = Accounts::load(Some(&dir));
        assert!(accounts.active().is_none());
        accounts.add(
            KIND_COOKIE,
            "secret-cookie",
            json!({ "user": { "id": "1", "name": "builderman", "displayName": "Builder" }, "universes": [] }),
        );
        accounts.add(
            KIND_KEY,
            "secret-key",
            json!({ "user": { "id": "2", "name": "two", "displayName": "two" } }),
        );
        // Signing in again replaces, not duplicates.
        accounts.add(
            KIND_COOKIE,
            "fresh",
            json!({ "user": { "id": "1", "name": "builderman", "displayName": "Builder" } }),
        );
        assert_eq!(accounts.list.len(), 2);
        let reloaded = Accounts::load(Some(&dir));
        assert_eq!(reloaded.list.len(), 2);
        assert_eq!(reloaded.active().map(|a| a.secret.as_str()), Some("fresh"));
        let cloud = Cloud {
            accounts: reloaded,
            busy: true,
            error: "x".into(),
        };
        let state: Value = serde_json::from_str(&cloud.state_json()).unwrap();
        assert_eq!(state["available"], true);
        assert_eq!(state["connected"], true);
        assert_eq!(state["kind"], "cookie");
        assert_eq!(state["hasKey"], false);
        assert_eq!(state["accounts"][0]["label"], "Builder (@builderman)");
        assert_eq!(state["accounts"][0]["active"], true);
        assert_eq!(state["busy"], true);
        assert!(!cloud.state_json().contains("fresh"));
        let raw = std::fs::read(dir.join("accounts.bin")).unwrap();
        assert!(!raw.is_empty());
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn keeps_opened_groups() {
        let old =
            json!({ "groups": [ { "id": "5", "loaded": true, "universes": [ { "id": "9" } ] } ] });
        let mut fresh =
            json!({ "groups": [ { "id": "5", "loaded": false, "universes": [] }, { "id": "6" } ] });
        keep_loaded_groups(&old, &mut fresh);
        assert_eq!(fresh["groups"][0]["loaded"], true);
        assert_eq!(fresh["groups"][0]["universes"][0]["id"], "9");
    }
}
