//! Saving a place to Roblox, the way Studio's File menu offers it: save,
//! save with notes, save as (over another place), publish and publish as.
//! The menu entries, the version-notes fields and the place picker; the
//! page wires them up in `web::cloudsave`.

use std::fmt::Write;

use crate::cloud::{CloudState, CloudTarget, Section, Universe};
use crate::icons::{icon, symbols as s};
use crate::ui::{esc, MenuItem};

/// Studio's limits for a version's name, its notes and their lines.
pub const MAX_TITLE: usize = 50;
pub const MAX_NOTES: usize = 1000;
pub const MAX_NOTE_LINES: usize = 25;

/// The menu's Roblox entries. `bound`: the document came from a place
/// (plain "save" and "publish" go back there); `can_upload`: it is a
/// place and an account is connected, so it can go over any place;
/// `publish_only`: the account is a roblox.com sign-in, which Roblox lets
/// publish but not save — the save entries then explain that.
pub fn menu_items(
    bound: bool,
    can_upload: bool,
    publish_only: bool,
) -> Vec<Option<MenuItem<'static>>> {
    let key_only = if publish_only {
        tr!("API-ключ", "API key")
    } else {
        ""
    };
    let mut items = Vec::new();
    if bound {
        items.push(Some((
            "cloud-save",
            s::CLOUD_UPLOAD,
            tr!("Сохранить в Roblox", "Save to Roblox"),
            key_only,
        )));
        items.push(Some((
            "cloud-save-notes",
            s::EDIT_NOTE,
            tr!("Сохранить с заметками…", "Save with notes…"),
            key_only,
        )));
    }
    if bound || can_upload {
        items.push(Some((
            "cloud-save-as",
            s::DRIVE_FILE_MOVE,
            tr!("Сохранить в Roblox как…", "Save to Roblox as…"),
            key_only,
        )));
    }
    if bound {
        items.push(Some((
            "cloud-publish",
            s::PUBLISH,
            tr!("Опубликовать…", "Publish…"),
            "",
        )));
    }
    if bound || can_upload {
        items.push(Some((
            "cloud-publish-as",
            s::PUBLISHED_WITH_CHANGES,
            tr!("Опубликовать как…", "Publish as…"),
            "",
        )));
    }
    items
}

/// A version's name and notes. `required`: the name must be filled in
/// (Studio's "Save with Notes" asks for one); otherwise both are optional.
pub fn notes_fields(required: bool) -> String {
    let title_label = if required {
        tr!("Название версии *", "Version name *")
    } else {
        tr!("Название версии", "Version name")
    };
    format!(
        "<label class=\"field\"><input id=\"v-title\" type=\"text\" maxlength=\"{MAX_TITLE}\" autocomplete=\"off\" enterkeyhint=\"next\"><span class=\"lbl\">{title_label}</span></label>\
<label class=\"field area\"><textarea id=\"v-notes\" rows=\"4\" maxlength=\"{MAX_NOTES}\" autocomplete=\"off\"></textarea><span class=\"lbl\">{}</span></label>\
<div class=\"field-error\" id=\"v-error\" hidden></div>",
        tr!("Что изменилось", "What changed")
    )
}

/// Checks a version's name and notes against Studio's limits; the error
/// to show, if any.
pub fn check_notes(title: &str, notes: &str, required: bool) -> Option<&'static str> {
    if required && title.trim().is_empty() {
        return Some(tr!("Введите название версии", "Enter a version name"));
    }
    if title.chars().count() > MAX_TITLE {
        return Some(tr!(
            "Название — не длиннее 50 символов",
            "The name can be up to 50 characters"
        ));
    }
    if notes.chars().count() > MAX_NOTES {
        return Some(tr!(
            "Заметки — не длиннее 1000 символов",
            "Notes can be up to 1000 characters"
        ));
    }
    if notes.lines().count() > MAX_NOTE_LINES {
        return Some(tr!(
            "Заметки — не больше 25 строк",
            "Notes can be up to 25 lines"
        ));
    }
    None
}

/// The body of the "save as" / "publish as" dialog: every place the
/// account can see, by game, to pick the one to go over. A signed-in
/// account's groups load on demand. `current`: the place the document
/// came from, marked as such.
pub fn place_picker(cloud: &CloudState, current: Option<&CloudTarget>) -> String {
    let mut out = String::from("<div class=\"pl\" id=\"pick-list\">");
    let mut any = false;
    if cloud.is_cookie() {
        for (section, label) in [
            (Section::Own, tr!("Мои игры", "My games")),
            (Section::Shared, tr!("Общие", "Shared")),
            (Section::Archived, tr!("Архив", "Archive")),
        ] {
            let list: Vec<&Universe> = cloud.section(section).collect();
            if list.is_empty() {
                continue;
            }
            any = true;
            let _ = write!(out, "<div class=\"pl-head\">{label}</div>");
            for universe in list {
                pick_universe(&mut out, universe, current);
            }
        }
        // Places added by ID that none of the lists above holds.
        let known = [Section::Own, Section::Shared, Section::Archived].map(Section::key);
        let added: Vec<&Universe> = cloud
            .universes
            .iter()
            .filter(|universe| !known.contains(&universe.section.as_str()))
            .collect();
        if !added.is_empty() {
            any = true;
            let _ = write!(
                out,
                "<div class=\"pl-head\">{}</div>",
                tr!("Добавленные", "Added")
            );
            for universe in added {
                pick_universe(&mut out, universe, current);
            }
        }
        for group in &cloud.groups {
            any = true;
            let _ = write!(
                out,
                "<div class=\"pl-head\">{}{}</div>",
                icon(s::GROUPS),
                esc(&group.name)
            );
            if !group.loaded {
                let _ = write!(
                    out,
                    "<button class=\"li st\" data-act=\"cloud-pick-group\" data-key=\"{}\"><span class=\"txt\"><div class=\"head\">{}</div></span><span class=\"trail\">{}</span></button>",
                    esc(&group.id),
                    tr!("Показать игры группы", "Show the group's games"),
                    icon(s::CHEVRON_RIGHT)
                );
            } else if group.universes.is_empty() {
                let _ = write!(
                    out,
                    "<div class=\"li\"><span class=\"txt\"><div class=\"sup\">{}</div></span></div>",
                    tr!("В группе нет игр", "The group has no games")
                );
            }
            for universe in &group.universes {
                pick_universe(&mut out, universe, current);
            }
        }
    } else {
        for universe in &cloud.universes {
            any = true;
            pick_universe(&mut out, universe, current);
        }
    }
    if !any {
        let _ = write!(
            out,
            "<div class=\"pl-empty\">{}</div>",
            tr!("Здесь пока нет плейсов.", "No places here yet.")
        );
    }
    let _ = write!(
        out,
        "</div><button class=\"btn text has-icon st pl-id\" data-act=\"cloud-pick-id\">{}{}</button>",
        icon(s::ADD),
        tr!("Другой плейс по ID", "Another place by ID")
    );
    out
}

fn pick_universe(out: &mut String, universe: &Universe, current: Option<&CloudTarget>) {
    let game = if universe.name.is_empty() {
        &universe.id
    } else {
        &universe.name
    };
    let _ = write!(out, "<div class=\"pl-game\">{}</div>", esc(game));
    for place in &universe.places {
        let here = current.is_some_and(|target| target.place == place.id);
        let detail = match (place.root, here) {
            (_, true) => tr!("Открыт сейчас", "Open now").to_string(),
            (true, false) => trf!("Стартовый · ID {}", "Start place · ID {}", place.id),
            (false, false) => format!("ID {}", place.id),
        };
        let _ = write!(
            out,
            "<button class=\"li two st{}\" data-act=\"cloud-pick\" data-u=\"{}\" data-p=\"{}\"><span class=\"lead\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span></button>",
            if here { " here" } else { "" },
            esc(&universe.id),
            esc(&place.id),
            icon(if here { s::CHECK } else { s::C_PUBLIC }),
            esc(if place.name.is_empty() { &place.id } else { &place.name }),
            esc(&detail)
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(json: &str) -> CloudState {
        CloudState::parse(json)
    }

    #[test]
    fn menu_matches_what_the_document_can_do() {
        let acts = |items: Vec<Option<MenuItem<'static>>>| {
            items
                .into_iter()
                .flatten()
                .map(|item| item.0)
                .collect::<Vec<_>>()
        };
        assert_eq!(
            acts(menu_items(true, true, false)),
            [
                "cloud-save",
                "cloud-save-notes",
                "cloud-save-as",
                "cloud-publish",
                "cloud-publish-as"
            ]
        );
        // A local place file: only "as", since it has no place of its own.
        assert_eq!(
            acts(menu_items(false, true, false)),
            ["cloud-save-as", "cloud-publish-as"]
        );
        assert!(menu_items(false, false, false).is_empty());
        // A sign-in keeps the save entries, marked as needing a key.
        let items = menu_items(true, true, true);
        assert_eq!(items.len(), 5);
        assert!(!items[0].unwrap().3.is_empty());
        assert!(items[3].unwrap().3.is_empty());
    }

    #[test]
    fn notes_follow_studios_limits() {
        assert!(check_notes("", "", true).is_some());
        assert!(check_notes("  ", "x", true).is_some());
        assert!(check_notes("", "", false).is_none());
        assert!(check_notes("Fix doors", "Doors open both ways", true).is_none());
        assert!(check_notes(&"a".repeat(51), "", false).is_some());
        assert!(check_notes(&"я".repeat(50), "", false).is_none());
        assert!(check_notes("v", &"n".repeat(1001), false).is_some());
        assert!(check_notes("v", &"line\n".repeat(26), false).is_some());
        assert!(notes_fields(true).contains("maxlength=\"50\""));
    }

    #[test]
    fn picker_lists_places_by_game() {
        let cloud = state(
            r#"{"available":true,"connected":true,"kind":"key","universes":[
                {"id":"1","name":"Obby","places":[{"id":"10","name":"Start","root":true},{"id":"11","name":"Lobby <2>"}]},
                {"id":"2","name":"","places":[]}]}"#,
        );
        let current = CloudTarget {
            universe: "1".into(),
            place: "11".into(),
            name: "Lobby.rbxl".into(),
            publish_only: false,
        };
        let html = place_picker(&cloud, Some(&current));
        assert!(html.contains("data-act=\"cloud-pick\" data-u=\"1\" data-p=\"10\""));
        assert!(html.contains("Lobby &lt;2&gt;"));
        assert!(html.contains("st here\" data-act=\"cloud-pick\" data-u=\"1\" data-p=\"11\""));
        assert!(html.contains(">2</div>"));
        assert!(html.contains("cloud-pick-id"));
    }

    #[test]
    fn picker_offers_to_load_groups() {
        let cloud = state(
            r#"{"available":true,"connected":true,"kind":"cookie",
                "universes":[{"id":"1","name":"Mine","section":"own","places":[{"id":"10","name":"A","root":true}]}],
                "groups":[{"id":"7","name":"Studio","loaded":false},
                          {"id":"8","name":"Team","loaded":true,"universes":[{"id":"3","name":"G","places":[{"id":"30","name":"B"}]}]}]}"#,
        );
        let html = place_picker(&cloud, None);
        assert!(html.contains("data-act=\"cloud-pick-group\" data-key=\"7\""));
        assert!(html.contains("data-u=\"3\" data-p=\"30\""));
        assert!(html.contains("data-u=\"1\" data-p=\"10\""));
        assert!(!html.contains("pl-empty"));
        assert!(place_picker(&state("{}"), None).contains("pl-empty"));
    }
}
