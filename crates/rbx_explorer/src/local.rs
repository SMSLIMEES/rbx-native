//! Local copies of Roblox places: what a save that couldn't reach Roblox
//! (no internet, a refused upload) or an explicit "save locally" leaves on
//! the device. The host app keeps them — the Android app in its own files,
//! the Windows app in `%LOCALAPPDATA%` — until the place is saved to
//! Roblox; the page lists them, opens them and says which open document is
//! one.
//!
//! The host's list (`localSaves`), as JSON:
//!
//! ```json
//! [{ "universe": "1", "place": "2", "name": "Obby.rbxl", "size": 1234, "time": 1764000000000 }]
//! ```
//!
//! Places from the account also go into the recent list, with an id of
//! [`recent_id`] — tapping one downloads the place again (or offers the
//! local copy, when there is one).

use std::fmt::Write;

use serde_json::Value;

use crate::icons::{icon, svg, symbols as s};
use crate::ui::esc;

/// A place's copy kept on the device.
#[derive(Debug, Clone, PartialEq)]
pub struct LocalSave {
    pub universe: String,
    pub place: String,
    /// The place's file name (`Obby.rbxl`).
    pub name: String,
    pub size: usize,
    /// When it was saved: milliseconds since 1970.
    pub time: f64,
}

/// The host's list, newest first; anything malformed is skipped.
pub fn parse(json: &str) -> Vec<LocalSave> {
    let Ok(Value::Array(items)) = serde_json::from_str::<Value>(json) else {
        return Vec::new();
    };
    let text = |item: &Value, key: &str| match item.get(key) {
        Some(Value::String(text)) => text.clone(),
        Some(Value::Number(number)) => number.to_string(),
        _ => String::new(),
    };
    let mut list: Vec<LocalSave> = items
        .iter()
        .filter_map(|item| {
            let place = text(item, "place");
            if place.is_empty() {
                return None;
            }
            Some(LocalSave {
                universe: text(item, "universe"),
                name: {
                    let name = text(item, "name");
                    if name.is_empty() {
                        crate::cloud::place_file_name("", &place)
                    } else {
                        name
                    }
                },
                place,
                size: item.get("size").and_then(Value::as_u64).unwrap_or(0) as usize,
                time: item.get("time").and_then(Value::as_f64).unwrap_or(0.0),
            })
        })
        .collect();
    list.sort_by(|a, b| b.time.total_cmp(&a.time));
    list
}

/// The copy of `place`, if there is one.
pub fn find<'a>(list: &'a [LocalSave], place: &str) -> Option<&'a LocalSave> {
    list.iter().find(|save| save.place == place)
}

/// The recent-list id of a place from the account.
pub fn recent_id(universe: &str, place: &str) -> String {
    format!("roblox:{universe}:{place}")
}

/// [`recent_id`]'s universe and place.
pub fn parse_recent_id(id: &str) -> Option<(String, String)> {
    let rest = id.strip_prefix("roblox:")?;
    let (universe, place) = rest.split_once(':')?;
    let digits = |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_digit());
    (digits(universe) && digits(place)).then(|| (universe.to_string(), place.to_string()))
}

fn stem(name: &str) -> &str {
    name.strip_suffix(".rbxlx")
        .or_else(|| name.strip_suffix(".rbxl"))
        .unwrap_or(name)
}

/// The start screen's card of local copies (nothing when there are none).
/// `when`: a time as the page shows it ("Today", "12.03").
pub fn home_section(list: &[LocalSave], when: &dyn Fn(f64) -> String) -> String {
    if list.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let _ = write!(
        out,
        "<div class=\"section-title\">{}</div><div class=\"list card\" id=\"local-list\">",
        tr!(
            "Локальные сохранения · не в Roblox",
            "Local saves · not on Roblox"
        )
    );
    for save in list {
        let _ = write!(
            out,
            "<div class=\"li-split\"><button class=\"li two st\" data-act=\"local-open\" data-u=\"{u}\" data-p=\"{p}\"><span class=\"lead local\">{}</span><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span><span class=\"trail\">{}</span></button><button class=\"icon-btn local-del\" data-act=\"local-delete\" data-u=\"{u}\" data-p=\"{p}\" title=\"{del}\" aria-label=\"{del}\">{}</button></div>",
            icon(s::CLOUD_OFF),
            esc(stem(&save.name)),
            esc(&trf!(
                "Локальная копия · {}",
                "Local copy · {}",
                crate::props::human_bytes(save.size)
            )),
            esc(&when(save.time)),
            svg(s::DELETE, "i"),
            u = esc(&save.universe),
            p = esc(&save.place),
            del = tr!("Удалить локальную копию", "Delete the local copy"),
        );
    }
    out.push_str("</div>");
    out
}

/// The question when a place with a local copy is opened: that copy, or
/// the version on Roblox. `when`: the copy's time, written out.
pub fn choice_body(save: &LocalSave, when: &str) -> String {
    trf!(
        "У «{}» есть локальная копия от {} — её ещё нет в Roblox.<br><br>Откройте её, чтобы продолжить с того места, где остановились. Версия из Roblox этих правок не содержит; локальная копия останется, пока плейс не сохранится в Roblox.",
        "“{}” has a local copy from {} — it isn't on Roblox yet.<br><br>Open it to carry on where you left off. The version on Roblox lacks those edits; the local copy stays until the place is saved to Roblox.",
        esc(stem(&save.name)),
        esc(when)
    )
}

/// The confirmation before a local copy is deleted.
pub fn delete_body(save: &LocalSave) -> String {
    trf!(
        "Правки из локальной копии «{}», которых нет в Roblox, пропадут.",
        "The edits in the local copy of “{}” that Roblox doesn't have will be lost.",
        esc(stem(&save.name))
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_host_list() {
        let list = parse(
            r#"[{"universe":"1","place":"20","name":"Old.rbxl","size":10,"time":5},
                {"universe":1,"place":30,"size":7,"time":9},
                {"universe":"1","name":"no place"},
                "junk"]"#,
        );
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].place, "30");
        assert_eq!(list[0].universe, "1");
        assert!(list[0].name.ends_with(".rbxl"));
        assert_eq!(list[1].name, "Old.rbxl");
        assert_eq!(find(&list, "20").map(|s| s.size), Some(10));
        assert!(find(&list, "99").is_none());
        assert!(parse("{}").is_empty());
        assert!(parse("not json").is_empty());
    }

    #[test]
    fn recent_ids_round_trip() {
        let id = recent_id("123", "456");
        assert_eq!(parse_recent_id(&id), Some(("123".into(), "456".into())));
        assert_eq!(parse_recent_id("content://x"), None);
        assert_eq!(parse_recent_id("roblox:1:"), None);
        assert_eq!(parse_recent_id("roblox:1:2x"), None);
        assert_eq!(parse_recent_id(r"C:\games\a.rbxl"), None);
    }

    #[test]
    fn draws_the_section() {
        assert!(home_section(&[], &|_| String::new()).is_empty());
        let save = LocalSave {
            universe: "1".into(),
            place: "2".into(),
            name: "A<b>.rbxl".into(),
            size: 2048,
            time: 0.0,
        };
        let html = home_section(std::slice::from_ref(&save), &|_| "Today".into());
        assert!(html.contains("data-act=\"local-open\" data-u=\"1\" data-p=\"2\""));
        assert!(html.contains("data-act=\"local-delete\""));
        assert!(html.contains("A&lt;b&gt;"));
        assert!(!html.contains(".rbxl"));
        assert!(choice_body(&save, "today").contains("A&lt;b&gt;"));
    }
}
