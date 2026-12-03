//! The Roblox account side: what the host knows about the user's Open Cloud
//! connection, as the page renders it.
//!
//! The host (the Android app) does all the talking to Roblox and holds the
//! API key; the page only ever sees this summary, as JSON from
//! `rbxHost.cloudState()`:
//!
//! ```json
//! { "available": true, "connected": true, "busy": false, "error": "",
//!   "keyName": "RobloxExplorer", "canDownload": true, "canPublish": true,
//!   "user": { "id": "1", "name": "builderman", "displayName": "Builder" },
//!   "universes": [ { "id": "10", "name": "My game",
//!                    "places": [ { "id": "20", "name": "Lobby", "root": true } ] } ] }
//! ```
//!
//! With several accounts, `accounts` lists them all (`[{ "id", "kind",
//! "label", "active" }]`) and the rest describes the active one. `kind` is
//! `"key"` (an Open Cloud API key) or `"cookie"` (signed in to Roblox);
//! a cookie account also sorts its universes into `section`s (`"own"`,
//! `"shared"`, `"archived"`) and lists the user's `groups`
//! (`[{ "id", "name", "loaded", "universes": [...] }]`), whose universes
//! the host fetches when the user opens the group.
//!
//! Ids stay strings: they are 64-bit and the page's numbers are doubles.

use serde_json::Value;

/// The account as the host reports it.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudState {
    /// Whether the host can talk to Roblox at all (false in a plain browser,
    /// where cross-origin calls to Roblox are refused).
    pub available: bool,
    /// Whether an API key is stored.
    pub connected: bool,
    /// Whether the host is busy (connecting, refreshing, downloading).
    pub busy: bool,
    /// The last failure, for the account screen.
    pub error: String,
    /// The API key's own name, as given on Creator Dashboard.
    pub key_name: String,
    /// Whether the key may download places (`legacy-asset` → Manage).
    pub can_download: bool,
    /// Whether the key may save/publish places (`universe-places` → Write).
    pub can_publish: bool,
    pub user: Option<CloudUser>,
    pub universes: Vec<Universe>,
    /// Every account on the phone; the active one is described above.
    pub accounts: Vec<Account>,
    /// How the active account signs in: `"key"` or `"cookie"`.
    pub kind: String,
    /// Groups whose places the user may edit (cookie accounts).
    pub groups: Vec<Group>,
    /// Whether a sign-in carries an API key of its own (to save without
    /// publishing).
    pub has_key: bool,
    /// Whether the key may write to every game of the user and their groups
    /// ("Restrict by Experience" off); otherwise only [`Self::key_universes`].
    pub key_all: bool,
    pub key_universes: Vec<String>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Account {
    pub id: String,
    pub kind: String,
    pub label: String,
    pub active: bool,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Group {
    pub id: String,
    pub name: String,
    /// Whether `universes` has been fetched.
    pub loaded: bool,
    pub universes: Vec<Universe>,
}

/// Which list of a cookie account's places shows.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Section {
    #[default]
    Own,
    Shared,
    Archived,
    Groups,
}

impl Section {
    pub fn key(self) -> &'static str {
        match self {
            Section::Own => "own",
            Section::Shared => "shared",
            Section::Archived => "archived",
            Section::Groups => "groups",
        }
    }

    pub fn from_key(key: &str) -> Section {
        match key {
            "shared" => Section::Shared,
            "archived" => Section::Archived,
            "groups" => Section::Groups,
            _ => Section::Own,
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudUser {
    pub id: String,
    pub name: String,
    pub display_name: String,
}

/// An experience and the places in it the app knows of.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Universe {
    pub id: String,
    pub name: String,
    pub places: Vec<CloudPlace>,
    /// `"own"`, `"shared"`, `"archived"`, or empty (an API key's list).
    pub section: String,
    /// Who made it, when that is not the user (shared games).
    pub creator: String,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudPlace {
    pub id: String,
    pub name: String,
    /// The experience's start place.
    pub root: bool,
}

/// What the account screen shows, beyond the host's state.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CloudView {
    pub section: Section,
    /// The group whose places are open, in [`Section::Groups`].
    pub group: Option<String>,
    /// Adding another account: the sign-in screen, though one is connected.
    pub adding: bool,
}

/// Where an open document lives on Roblox, so "save" can go back there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CloudTarget {
    pub universe: String,
    pub place: String,
    pub name: String,
    /// Uploads with a sign-in (not a key) always publish: Roblox's
    /// upload for those has no separate "saved" version.
    pub publish_only: bool,
}

/// An id that may arrive as a JSON string or number.
fn id(value: &Value) -> String {
    match value {
        Value::String(text) => text.clone(),
        Value::Number(number) => number.to_string(),
        _ => String::new(),
    }
}

fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

fn flag(value: &Value, key: &str) -> bool {
    value.get(key).and_then(Value::as_bool).unwrap_or(false)
}

impl CloudState {
    /// Reads the host's JSON. Anything unreadable is "not available", the
    /// same as a host that has no account support.
    pub fn parse(json: &str) -> Self {
        let Ok(root) = serde_json::from_str::<Value>(json) else {
            return Self::default();
        };
        let user = root
            .get("user")
            .filter(|user| user.is_object())
            .map(|user| CloudUser {
                id: user.get("id").map(id).unwrap_or_default(),
                name: text(user, "name"),
                display_name: text(user, "displayName"),
            });
        let universes = parse_universes(root.get("universes"));
        let accounts = root
            .get("accounts")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|account| Account {
                        id: account.get("id").map(id).unwrap_or_default(),
                        kind: text(account, "kind"),
                        label: text(account, "label"),
                        active: flag(account, "active"),
                    })
                    .filter(|account| !account.id.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        let groups = root
            .get("groups")
            .and_then(Value::as_array)
            .map(|list| {
                list.iter()
                    .map(|group| Group {
                        id: group.get("id").map(id).unwrap_or_default(),
                        name: text(group, "name"),
                        loaded: flag(group, "loaded"),
                        universes: parse_universes(group.get("universes")),
                    })
                    .filter(|group| !group.id.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        Self {
            available: flag(&root, "available"),
            connected: flag(&root, "connected"),
            busy: flag(&root, "busy"),
            error: text(&root, "error"),
            key_name: text(&root, "keyName"),
            can_download: flag(&root, "canDownload"),
            can_publish: flag(&root, "canPublish"),
            user,
            universes,
            accounts,
            kind: text(&root, "kind"),
            groups,
            has_key: flag(&root, "hasKey"),
            key_all: flag(&root, "keyAll"),
            key_universes: root
                .get("keyUniverses")
                .and_then(Value::as_array)
                .map(|list| list.iter().map(id).filter(|id| !id.is_empty()).collect())
                .unwrap_or_default(),
        }
    }

    /// Whether the active account is signed in to Roblox (not a key).
    pub fn is_cookie(&self) -> bool {
        self.kind == "cookie"
    }

    /// Whether a place of universe `universe` can be saved without
    /// publishing: always with an API key account; with a sign-in only
    /// through its own key, if that key reaches the game.
    pub fn can_save(&self, universe: &str) -> bool {
        if !self.is_cookie() {
            return true;
        }
        self.has_key && (self.key_all || self.key_universes.iter().any(|id| id == universe))
    }

    /// Whether saving without publishing is possible at all (some game).
    pub fn can_save_any(&self) -> bool {
        !self.is_cookie() || self.has_key
    }

    /// The universes of one section.
    pub fn section(&self, section: Section) -> impl Iterator<Item = &Universe> {
        self.universes
            .iter()
            .filter(move |universe| universe.section == section.key())
    }

    /// The universe `id`, wherever it is listed (groups included).
    pub fn universe(&self, universe_id: &str) -> Option<&Universe> {
        self.universes
            .iter()
            .chain(self.groups.iter().flat_map(|group| &group.universes))
            .find(|universe| universe.id == universe_id)
    }
}

fn parse_universes(value: Option<&Value>) -> Vec<Universe> {
    value
        .and_then(Value::as_array)
        .map(|list| {
            list.iter()
                .map(|universe| Universe {
                    id: universe.get("id").map(id).unwrap_or_default(),
                    name: text(universe, "name"),
                    section: text(universe, "section"),
                    creator: text(universe, "creator"),
                    places: universe
                        .get("places")
                        .and_then(Value::as_array)
                        .map(|places| {
                            places
                                .iter()
                                .map(|place| CloudPlace {
                                    id: place.get("id").map(id).unwrap_or_default(),
                                    name: text(place, "name"),
                                    root: flag(place, "root"),
                                })
                                .filter(|place| !place.id.is_empty())
                                .collect()
                        })
                        .unwrap_or_default(),
                })
                .filter(|universe| !universe.id.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

impl CloudState {
    /// How many places the list shows.
    pub fn place_count(&self) -> usize {
        self.universes
            .iter()
            .map(|universe| universe.places.len())
            .sum()
    }

    /// The user as shown in the UI: "Builder (@builderman)".
    pub fn user_label(&self) -> String {
        match &self.user {
            Some(user) if !user.display_name.is_empty() && user.display_name != user.name => {
                format!("{} (@{})", user.display_name, user.name)
            }
            Some(user) if !user.name.is_empty() => format!("@{}", user.name),
            Some(user) => format!("ID {}", user.id),
            None => String::new(),
        }
    }

    /// The place `place_id` in `universe_id`, if listed.
    pub fn place(&self, universe_id: &str, place_id: &str) -> Option<(&Universe, &CloudPlace)> {
        let universe = self.universe(universe_id)?;
        let place = universe.places.iter().find(|place| place.id == place_id)?;
        Some((universe, place))
    }
}

/// A file name for a downloaded place: its name, made safe, plus `.rbxl`.
pub fn place_file_name(name: &str, place_id: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|ch| {
            if ch.is_control() || "/\\:*?\"<>|".contains(ch) {
                '_'
            } else {
                ch
            }
        })
        .collect();
    let cleaned = cleaned.trim();
    if cleaned.is_empty() {
        format!("place-{place_id}.rbxl")
    } else {
        format!("{cleaned}.rbxl")
    }
}

/// The place id in what the user typed: the id itself, or a game link
/// (`roblox.com/games/123456789/Name`, `?placeId=123`).
pub fn place_id_from(text: &str) -> Option<String> {
    let text = text.trim();
    let digits = |s: &str| -> Option<String> {
        let id: String = s.chars().take_while(char::is_ascii_digit).collect();
        (!id.is_empty() && id.len() <= 20).then_some(id)
    };
    for marker in ["/games/", "placeId=", "placeid=", "/places/"] {
        if let Some(index) = text.find(marker) {
            return digits(&text[index + marker.len()..]);
        }
    }
    if text.chars().all(|ch| ch.is_ascii_digit()) {
        digits(text)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_the_host_summary() {
        let state = CloudState::parse(
            r#"{"available":true,"connected":true,"busy":false,"error":"",
                "keyName":"phone","canDownload":true,"canPublish":false,
                "user":{"id":12345678901,"name":"builderman","displayName":"Builder"},
                "universes":[{"id":"10","name":"Game","places":[
                    {"id":"20","name":"Lobby","root":true},{"id":21,"name":"Arena"},{"name":"broken"}]},
                  {"name":"no id"}]}"#,
        );
        assert!(state.available && state.connected && !state.busy);
        assert!(state.can_download && !state.can_publish);
        assert_eq!(state.key_name, "phone");
        assert_eq!(state.user.as_ref().unwrap().id, "12345678901");
        assert_eq!(state.user_label(), "Builder (@builderman)");
        assert_eq!(state.universes.len(), 1);
        assert_eq!(state.place_count(), 2);
        let (universe, place) = state.place("10", "21").unwrap();
        assert_eq!(
            (universe.name.as_str(), place.name.as_str(), place.root),
            ("Game", "Arena", false)
        );
        assert!(state.place("10", "99").is_none());
    }

    #[test]
    fn accounts_sections_and_groups() {
        let state = CloudState::parse(
            r#"{"available":true,"connected":true,"kind":"cookie",
                "accounts":[{"id":"a","kind":"cookie","label":"@one","active":true},
                            {"id":"b","kind":"key","label":"@two"}],
                "universes":[{"id":"1","name":"Mine","section":"own","places":[{"id":"11","root":true}]},
                             {"id":"2","name":"Theirs","section":"shared","creator":"Friend","places":[]},
                             {"id":"3","name":"Old","section":"archived","places":[]}],
                "groups":[{"id":"9","name":"Studio","loaded":true,
                           "universes":[{"id":"4","name":"Group game","places":[{"id":"44"}]}]},
                          {"id":"8","name":"Other"}]}"#,
        );
        assert!(state.is_cookie());
        assert_eq!(state.accounts.len(), 2);
        assert!(state.accounts[0].active && !state.accounts[1].active);
        assert_eq!(state.section(Section::Own).count(), 1);
        assert_eq!(
            state.section(Section::Shared).next().unwrap().creator,
            "Friend"
        );
        assert_eq!(state.section(Section::Archived).count(), 1);
        assert!(state.groups[0].loaded && !state.groups[1].loaded);
        assert_eq!(state.place("4", "44").unwrap().0.name, "Group game");
        assert_eq!(Section::from_key("groups"), Section::Groups);
    }

    #[test]
    fn garbage_is_unavailable() {
        assert_eq!(CloudState::parse("not json"), CloudState::default());
        assert!(!CloudState::parse("{}").available);
        assert_eq!(
            CloudState::parse(r#"{"user":{"id":"7"}}"#).user_label(),
            "ID 7"
        );
    }

    #[test]
    fn place_ids() {
        assert_eq!(place_id_from(" 123456789 ").as_deref(), Some("123456789"));
        assert_eq!(
            place_id_from("https://www.roblox.com/games/920587237/Adopt-Me").as_deref(),
            Some("920587237")
        );
        assert_eq!(
            place_id_from("roblox://placeId=42&x=1").as_deref(),
            Some("42")
        );
        assert_eq!(place_id_from("my game"), None);
        assert_eq!(place_id_from(""), None);
    }

    #[test]
    fn file_names() {
        assert_eq!(place_file_name("My: Game?", "1"), "My_ Game_.rbxl");
        assert_eq!(place_file_name("  ", "42"), "place-42.rbxl");
    }
}
