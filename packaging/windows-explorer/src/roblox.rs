//! Roblox's web APIs, as far as the app needs them — the Windows twin of
//! the Android app's `RobloxCloud.kt` (same endpoints, same messages).
//! Blocking: call off the UI thread.
//!
//! Two ways to sign in. An Open Cloud API key (`x-api-key`): the official
//! route for third-party apps, the only one that can save a place without
//! publishing it, but a key sees only the games it was granted. Or a
//! signed-in session (the `.ROBLOSECURITY` cookie, as Studio and Rojo use
//! it): sees everything the user does and uploads through Studio's own
//! "publish" endpoint.

use std::cell::RefCell;

use serde_json::{json, Value};

use crate::lang::t;
use crate::net::{self, Request, Response};

/// A failure worth showing as is; `code` is Roblox's HTTP status, if any.
#[derive(Debug)]
pub struct CloudError {
    pub message: String,
    pub code: u16,
}

impl CloudError {
    pub fn new(message: impl Into<String>) -> CloudError {
        CloudError {
            message: message.into(),
            code: 0,
        }
    }
}

impl From<String> for CloudError {
    fn from(message: String) -> CloudError {
        CloudError::new(message)
    }
}

pub type Result<T> = std::result::Result<T, CloudError>;

pub const MAX_UPLOAD: usize = 10 * 1024 * 1024;
pub const MAX_SESSION_UPLOAD: usize = 100 * 1024 * 1024;
const MAX_TITLE: usize = 50;
const MAX_DESCRIPTION: usize = 1000;
const MAX_GROUPS: usize = 15;

#[derive(Clone, Debug, Default)]
pub struct KeyInfo {
    pub name: String,
    pub user_id: String,
    pub universes: Vec<String>,
    pub all_universes: bool,
    pub can_publish: bool,
    pub can_download: bool,
}

#[derive(Clone, Debug)]
pub struct Place {
    pub id: String,
    pub name: String,
    pub root: bool,
}

#[derive(Clone, Debug)]
pub struct Universe {
    pub id: String,
    pub name: String,
    pub places: Vec<Place>,
}

#[derive(Clone, Debug)]
pub struct User {
    pub id: String,
    pub name: String,
    pub display_name: String,
}

/// A game found by a search; `creator` is who made it.
#[derive(Clone, Debug)]
pub struct Found {
    pub id: String,
    pub name: String,
    pub root: String,
    pub creator: String,
}

#[derive(Clone, Debug)]
pub struct GroupInfo {
    pub id: String,
    pub name: String,
}

/// Roblox ids as strings (they are 64-bit; JSON may carry numbers).
fn id_of(value: Option<&Value>) -> String {
    match value {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        _ => String::new(),
    }
}

fn text_of(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

pub struct Roblox {
    secret: String,
    cookie: bool,
    /// The CSRF token Roblox's cookie endpoints hand out on a first 403.
    csrf: RefCell<String>,
}

impl Roblox {
    pub fn new(secret: &str, cookie: bool) -> Roblox {
        Roblox {
            secret: secret.to_string(),
            cookie,
            csrf: RefCell::new(String::new()),
        }
    }

    // ---- HTTP ---------------------------------------------------------------

    fn request(
        &self,
        method: &str,
        url: &str,
        body: Option<(&[u8], &str)>,
        auth: bool,
        user_agent: &str,
    ) -> Result<Response> {
        let response = self.send(method, url, body, auth, user_agent)?;
        if self.cookie && auth && response.code == 403 {
            if let Some(token) = response.header("x-csrf-token") {
                if !token.is_empty() && *self.csrf.borrow() != token {
                    // A cookie session must echo the token from its first refusal.
                    *self.csrf.borrow_mut() = token.to_string();
                    return self.send(method, url, body, auth, user_agent);
                }
            }
        }
        Ok(response)
    }

    fn get(&self, url: &str, auth: bool) -> Result<Response> {
        self.request("GET", url, None, auth, net::USER_AGENT)
    }

    fn send(
        &self,
        method: &str,
        url: &str,
        body: Option<(&[u8], &str)>,
        auth: bool,
        user_agent: &str,
    ) -> Result<Response> {
        let mut request = Request::new(method, url);
        request.user_agent = user_agent;
        request.timeout = if body.is_some() { 600 } else { 120 };
        if auth && self.cookie {
            // Only to Roblox itself: a CDN link from `download` gets no cookie.
            let host = url
                .split("://")
                .nth(1)
                .and_then(|rest| rest.split(['/', '?']).next())
                .unwrap_or_default()
                .to_ascii_lowercase();
            if host == "roblox.com" || host.ends_with(".roblox.com") {
                request = request.header("Cookie", &format!(".ROBLOSECURITY={}", self.secret));
                let csrf = self.csrf.borrow().clone();
                if !csrf.is_empty() {
                    request = request.header("X-CSRF-Token", &csrf);
                }
            }
        } else if auth {
            request = request.header("x-api-key", &self.secret);
        }
        if let Some((bytes, kind)) = body {
            request = request.body(bytes, kind);
        } else if method == "POST" {
            request = request.header("Content-Length", "0");
        }
        net::send(&request).map_err(|message| {
            CloudError::new(message.replace(
                &t("Нет связи с сервером", "Can't reach the server"),
                &t("Нет связи с Roblox", "Can't reach Roblox"),
            ))
        })
    }

    /// " (Roblox's own message)", if it gave one.
    fn detail(response: &Response) -> String {
        let json = response.json();
        let mut message = text_of(&json, "message");
        if message.is_empty() {
            message = json
                .get("errors")
                .and_then(|e| e.get(0))
                .map(|e| text_of(e, "message"))
                .unwrap_or_default();
        }
        if message.is_empty() {
            let text = response.text();
            if (1..=200).contains(&text.len()) && !text.trim_start().starts_with('<') {
                message = text;
            }
        }
        let message = message.trim();
        if message.is_empty() {
            String::new()
        } else {
            format!(" ({message})")
        }
    }

    fn failure(response: &Response) -> String {
        let detail = Self::detail(response);
        t(
            &format!("Ошибка Roblox {}{detail}.", response.code),
            &format!("Roblox error {}{detail}.", response.code),
        )
    }

    fn list_error(response: &Response) -> CloudError {
        let detail = Self::detail(response);
        CloudError::new(t(
            &format!(
                "Не удалось получить список игр ({}){detail}.",
                response.code
            ),
            &format!(
                "Couldn't get the list of games ({}){detail}.",
                response.code
            ),
        ))
    }

    // ---- signed in with a cookie -------------------------------------------

    pub fn authenticated(&self) -> Result<User> {
        let response = self.get("https://users.roblox.com/v1/users/authenticated", true)?;
        if response.code != 200 {
            return Err(CloudError::new(match response.code {
                401 | 403 => t(
                    "Roblox не принял вход: сеанс закончился или cookie скопирован не целиком. Войдите снова.",
                    "Roblox didn't accept the sign-in: the session ended or the cookie wasn't copied in full. Sign in again.",
                ),
                _ => Self::failure(&response),
            }));
        }
        let json = response.json();
        let id = id_of(json.get("id"));
        if id.is_empty() {
            return Err(CloudError::new(t(
                "Roblox не сообщил, чей это аккаунт.",
                "Roblox didn't say whose account this is.",
            )));
        }
        Ok(User {
            id,
            name: text_of(&json, "name"),
            display_name: text_of(&json, "displayName"),
        })
    }

    /// Games by creator, newest first, as Creator Hub lists them.
    pub fn search(&self, creator_type: &str, target: &str, archived: bool) -> Result<Vec<Found>> {
        let mut out = Vec::new();
        let mut cursor = String::new();
        for page in 0..10 {
            let mut url = format!(
                "https://apis.roblox.com/universes/v1/search?CreatorType={creator_type}&CreatorTargetId={target}&IsArchived={archived}&Surface=CreatorHubCreations&PageSize=50&SortParam=LastUpdated&SortOrder=Desc"
            );
            if !cursor.is_empty() {
                url.push_str(&format!("&Cursor={}", encode(&cursor)));
            }
            let response = self.get(&url, true)?;
            if response.code != 200 {
                if page == 0 {
                    return Err(Self::list_error(&response));
                }
                break;
            }
            let json = response.json();
            for game in json
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = id_of(game.get("id"));
                if id.is_empty() {
                    continue;
                }
                let mut creator = game
                    .get("creator")
                    .map(|c| text_of(c, "name"))
                    .unwrap_or_default();
                if creator.is_empty() {
                    creator = text_of(game, "creatorName");
                }
                out.push(Found {
                    id,
                    name: text_of(game, "name"),
                    root: id_of(game.get("rootPlaceId")),
                    creator,
                });
            }
            cursor = text_of(&json, "nextPageCursor");
            if cursor.is_empty() {
                break;
            }
        }
        Ok(out)
    }

    /// The same from the older develop API (`user` or `groups/{id}`).
    pub fn legacy_universes(&self, owner: &str, archived: bool) -> Result<Vec<Found>> {
        let mut out = Vec::new();
        let mut cursor = String::new();
        for page in 0..10 {
            let mut url =
                format!("https://develop.roblox.com/v1/{owner}/universes?limit=50&sortOrder=Desc");
            if !cursor.is_empty() {
                url.push_str(&format!("&cursor={}", encode(&cursor)));
            }
            let response = self.get(&url, true)?;
            if response.code != 200 {
                if page == 0 {
                    return Err(Self::list_error(&response));
                }
                break;
            }
            let json = response.json();
            for game in json
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                if game
                    .get("isArchived")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                    != archived
                {
                    continue;
                }
                let id = id_of(game.get("id"));
                if id.is_empty() {
                    continue;
                }
                out.push(Found {
                    id,
                    name: text_of(game, "name"),
                    root: id_of(game.get("rootPlaceId")),
                    creator: String::new(),
                });
            }
            cursor = text_of(&json, "nextPageCursor");
            if cursor.is_empty() {
                break;
            }
        }
        Ok(out)
    }

    pub fn manageable_groups(&self) -> Vec<GroupInfo> {
        let Ok(response) = self.get("https://develop.roblox.com/v1/user/groups/canmanage", true)
        else {
            return Vec::new();
        };
        if response.code != 200 {
            return Vec::new();
        }
        response
            .json()
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|group| {
                let id = id_of(group.get("id"));
                (!id.is_empty()).then(|| GroupInfo {
                    id,
                    name: text_of(group, "name"),
                })
            })
            .collect()
    }

    pub fn places_of(&self, found: &Found) -> Vec<Place> {
        self.places(&found.id, &found.root)
    }

    // ---- an API key ----------------------------------------------------------

    pub fn introspect(&self) -> Result<KeyInfo> {
        let body = json!({ "apiKey": self.secret }).to_string();
        let response = self.request(
            "POST",
            "https://apis.roblox.com/api-keys/v1/introspect",
            Some((body.as_bytes(), "application/json")),
            false,
            net::USER_AGENT,
        )?;
        if response.code != 200 {
            let detail = Self::detail(&response);
            return Err(CloudError::new(match response.code {
                400 | 401 | 404 => t(
                    "Roblox не принял ключ. Проверьте, что он скопирован целиком.",
                    "Roblox didn't accept the key. Check that it was copied in full.",
                ),
                403 => t(
                    &format!("Roblox не пускает с этим ключом{detail}. Если у ключа ограничены IP-адреса, снимите ограничение."),
                    &format!("Roblox refuses this key{detail}. If the key is limited to IP addresses, lift the limit."),
                ),
                _ => Self::failure(&response),
            }));
        }
        let json = response.json();
        if !json.get("enabled").and_then(Value::as_bool).unwrap_or(true) {
            return Err(CloudError::new(t(
                "Ключ выключен в Creator Dashboard. Включите его (Enable Key) и попробуйте снова.",
                "The key is disabled in Creator Dashboard. Enable it (Enable Key) and try again.",
            )));
        }
        if json
            .get("expired")
            .and_then(Value::as_bool)
            .unwrap_or(false)
        {
            return Err(CloudError::new(t(
                "Срок действия ключа истёк. Продлите его в Creator Dashboard или создайте новый.",
                "The key has expired. Extend it in Creator Dashboard or create a new one.",
            )));
        }
        let mut info = KeyInfo {
            name: text_of(&json, "name"),
            user_id: id_of(json.get("authorizedUserId")),
            ..KeyInfo::default()
        };
        for scope in json
            .get("scopes")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
        {
            let operations: Vec<String> = scope
                .get("operations")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|v| {
                    v.as_str()
                        .map(str::to_string)
                        .unwrap_or_else(|| v.to_string())
                })
                .collect();
            match scope.get("name").and_then(Value::as_str) {
                Some("universe-places") if operations.iter().any(|o| o == "write") => {
                    info.can_publish = true;
                    for id in scope
                        .get("universeIds")
                        .and_then(Value::as_array)
                        .into_iter()
                        .flatten()
                    {
                        let id = id_of(Some(id));
                        if id == "*" {
                            info.all_universes = true;
                        } else if !id.is_empty() && !info.universes.contains(&id) {
                            info.universes.push(id);
                        }
                    }
                }
                Some("legacy-asset") if operations.iter().any(|o| o == "manage") => {
                    info.can_download = true;
                }
                _ => {}
            }
        }
        Ok(info)
    }

    pub fn user(&self, user_id: &str) -> Option<User> {
        if user_id.is_empty() {
            return None;
        }
        let fallback = User {
            id: user_id.to_string(),
            name: String::new(),
            display_name: String::new(),
        };
        match self.get(
            &format!("https://users.roblox.com/v1/users/{user_id}"),
            false,
        ) {
            Ok(response) if response.code == 200 => {
                let json = response.json();
                Some(User {
                    id: user_id.to_string(),
                    name: text_of(&json, "name"),
                    display_name: text_of(&json, "displayName"),
                })
            }
            _ => Some(fallback),
        }
    }

    fn ids_in(&self, url: &str) -> Vec<String> {
        match self.get(url, false) {
            Ok(response) if response.code == 200 => response
                .json()
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
                .map(|game| id_of(game.get("id")))
                .filter(|id| !id.is_empty())
                .collect(),
            _ => Vec::new(),
        }
    }

    pub fn public_games(&self, user_id: &str) -> Vec<String> {
        if user_id.is_empty() {
            return Vec::new();
        }
        self.ids_in(&format!(
            "https://games.roblox.com/v2/users/{user_id}/games?accessFilter=Public&limit=50&sortOrder=Asc"
        ))
    }

    pub fn group_games(&self, user_id: &str) -> Vec<String> {
        if user_id.is_empty() {
            return Vec::new();
        }
        let Ok(response) = self.get(
            &format!("https://groups.roblox.com/v1/users/{user_id}/groups/roles"),
            false,
        ) else {
            return Vec::new();
        };
        if response.code != 200 {
            return Vec::new();
        }
        let groups: Vec<String> = response
            .json()
            .get("data")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter(|entry| {
                entry
                    .get("role")
                    .and_then(|r| r.get("rank"))
                    .and_then(Value::as_i64)
                    .unwrap_or(0)
                    > 1
            })
            .map(|entry| id_of(entry.get("group").and_then(|g| g.get("id"))))
            .filter(|id| !id.is_empty())
            .take(MAX_GROUPS)
            .collect();
        groups
            .iter()
            .flat_map(|group| {
                self.ids_in(&format!(
                    "https://games.roblox.com/v2/groups/{group}/games?accessFilter=Public&limit=50&sortOrder=Asc"
                ))
            })
            .collect()
    }

    /// Names and places of `ids`, in that order.
    pub fn universes(&self, ids: &[String]) -> Vec<Universe> {
        let mut names: std::collections::HashMap<String, (String, String)> = Default::default();
        for batch in ids.chunks(50) {
            let Ok(response) = self.get(
                &format!(
                    "https://games.roblox.com/v1/games?universeIds={}",
                    batch.join(",")
                ),
                false,
            ) else {
                continue;
            };
            if response.code != 200 {
                continue;
            }
            for game in response
                .json()
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                names.insert(
                    id_of(game.get("id")),
                    (text_of(game, "name"), id_of(game.get("rootPlaceId"))),
                );
            }
        }
        ids.iter()
            .map(|id| {
                let (mut name, mut root) = names.get(id).cloned().unwrap_or_default();
                if name.is_empty() {
                    // Private games are not in the public list; Open Cloud knows them.
                    if let Ok(response) = self.get(
                        &format!("https://apis.roblox.com/cloud/v2/universes/{id}"),
                        true,
                    ) {
                        if response.code == 200 {
                            let json = response.json();
                            name = text_of(&json, "displayName");
                            root = text_of(&json, "rootPlace")
                                .rsplit('/')
                                .next()
                                .unwrap_or_default()
                                .to_string();
                        }
                    }
                }
                Universe {
                    id: id.clone(),
                    name,
                    places: self.places(id, &root),
                }
            })
            .collect()
    }

    fn places(&self, universe: &str, root: &str) -> Vec<Place> {
        let mut out = Vec::new();
        let mut cursor = String::new();
        for _ in 0..10 {
            let mut url = format!(
                "https://develop.roblox.com/v1/universes/{universe}/places?limit=100&sortOrder=Asc"
            );
            if !cursor.is_empty() {
                url.push_str(&format!("&cursor={}", encode(&cursor)));
            }
            let Ok(response) = self.get(&url, self.cookie) else {
                break;
            };
            if response.code != 200 {
                break;
            }
            let json = response.json();
            for place in json
                .get("data")
                .and_then(Value::as_array)
                .into_iter()
                .flatten()
            {
                let id = id_of(place.get("id"));
                if id.is_empty() {
                    continue;
                }
                out.push(Place {
                    root: id == root,
                    id,
                    name: text_of(place, "name"),
                });
            }
            cursor = text_of(&json, "nextPageCursor");
            if cursor.is_empty() {
                break;
            }
        }
        if out.is_empty() && !root.is_empty() {
            out.push(Place {
                id: root.to_string(),
                name: String::new(),
                root: true,
            });
        }
        out.sort_by_key(|place| !place.root);
        out
    }

    pub fn universe_of(&self, place: &str) -> Result<String> {
        let response = self.get(
            &format!("https://apis.roblox.com/universes/v1/places/{place}/universe"),
            false,
        )?;
        let id = if response.code == 200 {
            id_of(response.json().get("universeId"))
        } else {
            String::new()
        };
        if id.is_empty() || id == "null" {
            return Err(CloudError::new(t(
                &format!("Плейс {place} не найден."),
                &format!("Place {place} not found."),
            )));
        }
        Ok(id)
    }

    /// The place's current saved version, as a place file.
    pub fn download(&self, place: &str) -> Result<Vec<u8>> {
        let response = if self.cookie {
            self.get(
                &format!("https://assetdelivery.roblox.com/v2/assetId/{place}"),
                true,
            )?
        } else {
            self.get(
                &format!("https://apis.roblox.com/asset-delivery-api/v1/assetId/{place}"),
                true,
            )?
        };
        if response.code != 200 {
            let detail = Self::detail(&response);
            return Err(CloudError::new(match response.code {
                401 if self.cookie => t("Сеанс Roblox закончился — войдите снова.", "The Roblox session ended — sign in again."),
                401 => t(&format!("Roblox не принял ключ{detail}."), &format!("Roblox didn't accept the key{detail}.")),
                403 if self.cookie => t(
                    &format!("Roblox не дал скачать этот плейс{detail}. Скачивать можно только плейсы, которые вам разрешено редактировать."),
                    &format!("Roblox didn't let you download this place{detail}. You can only download places you may edit."),
                ),
                403 => t(
                    &format!("Ключу не разрешено скачивать этот плейс{detail}. Добавьте ключу разрешение legacy-asset → Manage."),
                    &format!("The key may not download this place{detail}. Give the key the legacy-asset → Manage permission."),
                ),
                404 => t(&format!("Плейс не найден{detail}."), &format!("Place not found{detail}.")),
                429 => t("Слишком много запросов к Roblox. Подождите минуту.", "Too many requests to Roblox. Wait a minute."),
                _ => Self::failure(&response),
            }));
        }
        let json = response.json();
        let mut location = text_of(&json, "location");
        if location.is_empty() {
            location = json
                .get("locations")
                .and_then(|l| l.get(0))
                .map(|l| text_of(l, "location"))
                .unwrap_or_default();
        }
        if location.is_empty() {
            let reason = json
                .get("errors")
                .and_then(|e| e.get(0))
                .map(|e| text_of(e, "message"))
                .unwrap_or_default();
            let tail = if reason.is_empty() {
                ".".to_string()
            } else {
                format!(": {reason}.")
            };
            return Err(CloudError::new(
                t(
                    "Roblox не отдал файл плейса",
                    "Roblox didn't return the place file",
                ) + &tail,
            ));
        }
        let file = self.get(&location, false)?;
        if file.code != 200 {
            return Err(CloudError::new(t(
                &format!("Не удалось скачать файл плейса ({}).", file.code),
                &format!("Couldn't download the place file ({}).", file.code),
            )));
        }
        Ok(net::gunzip(file.body)?)
    }

    /// Uploads `bytes` as the place's new version; returns its number.
    pub fn upload(
        &self,
        universe: &str,
        place: &str,
        bytes: &[u8],
        xml: bool,
        publish: bool,
    ) -> Result<i64> {
        if self.cookie {
            return self.upload_as_session(place, bytes, xml);
        }
        let mb = bytes.len() / 1_048_576;
        if bytes.len() > MAX_UPLOAD {
            return Err(CloudError::new(t(
                &format!("Файл больше 10 МБ ({mb} МБ), а Roblox принимает места только до 10 МБ."),
                &format!(
                    "The file is over 10 MB ({mb} MB), and Roblox only accepts places up to 10 MB."
                ),
            )));
        }
        let kind = if publish { "Published" } else { "Saved" };
        let response = self.request(
            "POST",
            &format!("https://apis.roblox.com/universes/v1/{universe}/places/{place}/versions?versionType={kind}"),
            Some((bytes, if xml { "application/xml" } else { "application/octet-stream" })),
            true,
            net::USER_AGENT,
        )?;
        if response.code != 200 {
            let detail = Self::detail(&response);
            return Err(CloudError {
                message: match response.code {
                    400 => t(&format!("Roblox не принял файл{detail}."), &format!("Roblox didn't accept the file{detail}.")),
                    401 => t(&format!("Roblox не принял ключ{detail}."), &format!("Roblox didn't accept the key{detail}.")),
                    403 => t(
                        &format!("Ключу не разрешено сохранять в эту игру{detail}. Проверьте разрешение universe-places → Write и выбранные игры."),
                        &format!("The key may not save to this game{detail}. Check the universe-places → Write permission and the chosen games."),
                    ),
                    404 => t(&format!("Плейс не найден{detail}."), &format!("Place not found{detail}.")),
                    409 => t(
                        &format!("Roblox отказал{detail}. Возможно, плейс не из этой игры или в нём включён Team Create."),
                        &format!("Roblox refused{detail}. Maybe the place isn't from this game or Team Create is on."),
                    ),
                    429 => t("Слишком много сохранений подряд. Подождите минуту и повторите.", "Too many saves in a row. Wait a minute and try again."),
                    _ => Self::failure(&response),
                },
                code: response.code,
            });
        }
        Ok(response
            .json()
            .get("versionNumber")
            .and_then(Value::as_i64)
            .unwrap_or(0))
    }

    fn upload_as_session(&self, place: &str, bytes: &[u8], xml: bool) -> Result<i64> {
        if bytes.len() > MAX_SESSION_UPLOAD {
            let mb = bytes.len() / 1_048_576;
            return Err(CloudError::new(t(
                &format!("Файл слишком большой для Roblox ({mb} МБ)."),
                &format!("The file is too big for Roblox ({mb} MB)."),
            )));
        }
        let response = self.request(
            "POST",
            &format!("https://data.roblox.com/Data/Upload.ashx?assetid={place}"),
            Some((
                bytes,
                if xml {
                    "application/xml"
                } else {
                    "application/octet-stream"
                },
            )),
            true,
            "Roblox/WinInet",
        )?;
        if response.code != 200 {
            let detail = Self::detail(&response);
            return Err(CloudError {
                message: match response.code {
                    401 => t("Сеанс Roblox закончился — войдите снова.", "The Roblox session ended — sign in again."),
                    403 => t(
                        &format!("Roblox не разрешил сохранить в этот плейс{detail}. Нужны права на редактирование игры."),
                        &format!("Roblox didn't allow saving to this place{detail}. You need edit rights to the game."),
                    ),
                    404 => t(&format!("Плейс не найден{detail}."), &format!("Place not found{detail}.")),
                    409 => t(
                        &format!("Roblox отказал{detail}. Возможно, в плейсе идёт Team Create."),
                        &format!("Roblox refused{detail}. Maybe Team Create is running in the place."),
                    ),
                    429 => t("Слишком много сохранений подряд. Подождите минуту и повторите.", "Too many saves in a row. Wait a minute and try again."),
                    _ => Self::failure(&response),
                },
                code: response.code,
            });
        }
        // The body is the new version's asset version id, not its number.
        Ok(0)
    }

    /// Gives version `version` of `place` (0: the newest) a name and notes,
    /// as Studio's "Save to Roblox with Notes" does. Returns the version.
    pub fn save_notes(
        &self,
        place: &str,
        version: i64,
        title: &str,
        description: &str,
    ) -> Result<i64> {
        let number = if version > 0 {
            version
        } else {
            self.latest_version(place)?
        };
        let body = json!({
            "title": title.chars().take(MAX_TITLE).collect::<String>(),
            "description": description.chars().take(MAX_DESCRIPTION).collect::<String>(),
        })
        .to_string();
        let response = self.request(
            "POST",
            &format!("https://apis.roblox.com/place-version-history-api/v1/{place}/version/{number}/notes"),
            Some((body.as_bytes(), "application/json")),
            true,
            net::USER_AGENT,
        )?;
        if !(200..300).contains(&response.code) {
            return Err(CloudError::new(self.notes_failure(&response)));
        }
        Ok(number)
    }

    fn latest_version(&self, place: &str) -> Result<i64> {
        let response = self.get(
            &format!(
                "https://apis.roblox.com/place-version-history-api/v1/{place}/history?pageSize=10"
            ),
            true,
        )?;
        if response.code != 200 {
            return Err(CloudError::new(self.notes_failure(&response)));
        }
        let newest = response
            .json()
            .get("placeVersions")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|v| v.get("version").and_then(Value::as_i64))
            .max()
            .unwrap_or(0);
        if newest <= 0 {
            return Err(CloudError::new(t(
                "Roblox не показал номер новой версии.",
                "Roblox didn't show the new version's number.",
            )));
        }
        Ok(newest)
    }

    fn notes_failure(&self, response: &Response) -> String {
        let detail = Self::detail(response);
        match response.code {
            401 | 403 if self.cookie => t(
                &format!("Roblox не разрешил добавить заметки{detail}."),
                &format!("Roblox didn't allow adding notes{detail}."),
            ),
            401 | 403 => t(
                &format!("Заметки к версиям Roblox принимает только при входе через roblox.com, не по API-ключу{detail}."),
                &format!("Roblox only takes version notes with a roblox.com sign-in, not with an API key{detail}."),
            ),
            400 => t(
                &format!("Roblox не принял заметки{detail}. Возможно, текст не прошёл модерацию."),
                &format!("Roblox didn't accept the notes{detail}. Maybe the text didn't pass moderation."),
            ),
            404 => t(&format!("Roblox не нашёл эту версию{detail}."), &format!("Roblox didn't find this version{detail}.")),
            429 => t("Слишком много запросов к Roblox. Подождите минуту.", "Too many requests to Roblox. Wait a minute."),
            _ => Self::failure(response),
        }
    }
}

/// The cookie's value out of whatever the user pasted: the bare value,
/// `.ROBLOSECURITY=value`, or a whole Cookie header.
pub fn clean_cookie(text: &str) -> String {
    let trimmed = text.trim().trim_matches(|c| c == '"' || c == '\'');
    let part = trimmed
        .split(';')
        .map(str::trim)
        .find(|p| p.starts_with(".ROBLOSECURITY="));
    part.map_or(trimmed, |p| &p[".ROBLOSECURITY=".len()..])
        .trim()
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cleans_cookies() {
        assert_eq!(clean_cookie(" abc "), "abc");
        assert_eq!(
            clean_cookie("a=1; .ROBLOSECURITY=_|WARNING|xyz; b=2"),
            "_|WARNING|xyz"
        );
        assert_eq!(clean_cookie("\".ROBLOSECURITY=q\""), "q");
    }

    #[test]
    fn encodes_query_values() {
        assert_eq!(encode("a b/+="), "a%20b%2F%2B%3D");
    }

    #[test]
    fn reads_ids() {
        assert_eq!(id_of(Some(&json!(123456789012u64))), "123456789012");
        assert_eq!(id_of(Some(&json!("7"))), "7");
        assert_eq!(id_of(None), "");
    }
}
