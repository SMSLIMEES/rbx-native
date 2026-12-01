//! The desktop layout (a computer's window): the Explorer at the left,
//! the open scripts in tabs in the middle, Properties at the right. The
//! phone layout is [`crate::ui`]'s; the pieces both share live there.

use std::fmt::Write;

use rbx_dom::Ref;

use crate::document::{is_script_class, Document};
use crate::explorer::path_names;
use crate::icons::{class_icon, icon, svg, symbols as s};
use crate::props::group_digits;
use crate::ui::{code_box, doc_bar, doc_toolbar, esc, find_bar, icon_btn, Tab};

/// The document screen's frame on a computer. The tree (or script list),
/// the tabs, the middle and the Properties panel are filled in after.
pub fn desk_screen(document: &Document, tab: Tab, query: &str, script_count: usize) -> String {
    let mut out = String::new();
    out.push_str("<section class=\"screen desk\" data-screen=\"doc\">");
    out.push_str(&doc_bar(document));
    out.push_str("<div class=\"desk-body\" id=\"desk\"><aside class=\"pane left-pane\" id=\"left-pane\"><div class=\"pane-head\">");
    let (tree_on, scripts_on) = match tab {
        Tab::Tree => (" on", ""),
        Tab::Scripts => ("", " on"),
    };
    let _ = write!(
        out,
        "<button class=\"seg st{tree_on}\" data-act=\"tab-tree\">{}{}</button>",
        svg(s::ACCOUNT_TREE, "i xs"),
        tr!("Проводник", "Explorer")
    );
    let edited = document.edited_count();
    let badge = if edited > 0 {
        format!("<span class=\"badge\">{edited}</span>")
    } else {
        String::new()
    };
    let _ = write!(
        out,
        "<button class=\"seg st{scripts_on}\" data-act=\"tab-scripts\">{}{} <span class=\"cnt\">{}</span>{badge}</button><span class=\"grow\"></span>",
        svg(s::CODE_BLOCKS, "i xs"),
        tr!("Скрипты", "Scripts"),
        group_digits(script_count)
    );
    out.push_str(&icon_btn(
        "doc-insert",
        s::ADD,
        tr!("Вставить объект (Ctrl+I)", "Insert object (Ctrl+I)"),
        " sm",
    ));
    out.push_str("</div>");
    out.push_str(&doc_toolbar(tab, query));
    match tab {
        Tab::Tree => out.push_str(
            "<div class=\"tree\" id=\"tree\"><div class=\"spacer\" id=\"spacer\"></div></div>",
        ),
        Tab::Scripts => out.push_str("<div class=\"scroll\" id=\"slist\"></div>"),
    }
    out.push_str("</aside><div class=\"split\" data-split=\"left\"></div>");
    out.push_str("<main class=\"pane code-pane\"><div class=\"tabs-row\"><div class=\"tabs\" id=\"tabs\" role=\"tablist\"></div><div class=\"tab-tools\" id=\"tab-tools\"></div></div><div class=\"mid\" id=\"center\"></div></main>");
    let _ = write!(
        out,
        "<div class=\"split\" data-split=\"right\"></div><aside class=\"pane right-pane\"><div class=\"pane-head\"><span class=\"pane-title\">{}{}</span></div><div class=\"props\" id=\"props\"></div></aside></div></section>",
        svg(s::TUNE, "i xs"),
        tr!("Свойства", "Properties")
    );
    out
}

/// One tab per open script; `active` is the one shown.
pub fn desk_tabs(document: &Document, tabs: &[Ref], active: Option<Ref>) -> String {
    let dom = document.dom();
    let mut out = String::new();
    for referent in tabs {
        let Some(instance) = dom.get(*referent) else {
            continue;
        };
        let (glyph, family) = class_icon(instance.class());
        let on = active == Some(*referent);
        let value = referent.value();
        let dirty = document.is_edited(*referent);
        // The shown tab's dot is the one the editor toggles as you type.
        let dot = if on {
            format!(
                "<span class=\"dirty-dot\" id=\"ed-dirty\"{}></span>",
                if dirty { "" } else { " hidden" }
            )
        } else if dirty {
            "<span class=\"dirty-dot\"></span>".to_string()
        } else {
            String::new()
        };
        let _ = write!(
            out,
            "<div class=\"dtab st{}\" data-act=\"tab-open\" data-ref=\"{value}\" role=\"tab\" aria-selected=\"{on}\" title=\"{}\"><span class=\"ic {}\">{}</span><span class=\"tn\">{}</span>{dot}<button class=\"tx\" data-act=\"tab-close\" data-ref=\"{value}\" aria-label=\"{}\" title=\"{}\">{}</button></div>",
            if on { " on" } else { "" },
            esc(&path_names(dom, *referent).join(" › ")),
            family.css(),
            svg(glyph, "i xs"),
            esc(instance.name()),
            tr!("Закрыть вкладку", "Close tab"),
            tr!("Закрыть (Ctrl+W)", "Close (Ctrl+W)"),
            svg(s::CLOSE_SMALL, "i xs")
        );
    }
    out
}

/// The script's buttons, at the right of the tabs.
pub fn desk_tools() -> String {
    let mut out = String::new();
    out.push_str(&icon_btn(
        "undo",
        s::UNDO,
        tr!("Отменить (Ctrl+Z)", "Undo (Ctrl+Z)"),
        " sm\" id=\"b-undo",
    ));
    out.push_str(&icon_btn(
        "redo",
        s::REDO,
        tr!("Повторить (Ctrl+Y)", "Redo (Ctrl+Y)"),
        " sm\" id=\"b-redo",
    ));
    out.push_str(&icon_btn(
        "find",
        s::SEARCH,
        tr!("Найти (Ctrl+F)", "Find (Ctrl+F)"),
        " sm\" id=\"b-find",
    ));
    out.push_str(&icon_btn(
        "editor-menu",
        s::MORE_VERT,
        tr!("Ещё", "More"),
        " sm",
    ));
    out
}

/// The middle with a script open: find bar and code, no key row (a
/// computer has a keyboard) and suggestions as a list at the caret.
pub fn desk_editor() -> String {
    format!(
        "{}<div class=\"editor\">{}</div>",
        find_bar(),
        code_box(true)
    )
}

/// The middle with no script shown: a sad face when the selection is
/// something else, an invitation when nothing is.
pub fn desk_placeholder(document: &Document, selected: Option<Ref>) -> String {
    let dom = document.dom();
    let selected = selected.and_then(|referent| dom.get(referent));
    match selected {
        Some(instance) if !is_script_class(instance.class()) => format!(
            "<div class=\"empty desk-empty\"><div class=\"badge-icon sad\">{}</div><div class=\"t\">{}</div><div>{}</div></div>",
            icon(s::SENTIMENT_DISSATISFIED),
            tr!("Это не скрипт", "This is not a script"),
            trf!(
                "«{}» — это {}. Выберите скрипт в проводнике, чтобы открыть его здесь.",
                "“{}” is a {}. Pick a script in the Explorer to open it here.",
                esc(instance.name()),
                esc(instance.class())
            )
        ),
        _ => format!(
            "<div class=\"empty desk-empty\"><div class=\"badge-icon\">{}</div><div class=\"t\">{}</div><div>{}</div></div>",
            icon(s::DESCRIPTION),
            tr!("Скрипт не открыт", "No script open"),
            tr!(
                "Выберите скрипт в проводнике — он откроется во вкладке. Открыть можно сразу несколько.",
                "Pick a script in the Explorer and it opens in a tab. You can open several at once."
            )
        ),
    }
}

/// The Properties panel with nothing selected.
pub fn props_empty() -> String {
    format!(
        "<div class=\"empty desk-empty\"><div class=\"badge-icon\">{}</div><div>{}</div></div>",
        icon(s::TUNE),
        tr!(
            "Выберите объект в проводнике, чтобы увидеть и изменить его свойства.",
            "Pick an object in the Explorer to see and edit its properties."
        )
    )
}

/// The field that renames a tree row in place (double-click, F2).
pub fn rename_field(name: &str) -> String {
    format!(
        "<input class=\"rn\" id=\"rn\" value=\"{}\" spellcheck=\"false\" autocomplete=\"off\" aria-label=\"{}\">",
        esc(name),
        tr!("Новое имя", "New name")
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn document() -> Document {
        let bytes = std::fs::read(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../assets/tests/FPS.rbxm"
        ))
        .unwrap();
        Document::open("FPS.rbxm", &bytes).unwrap()
    }

    /// The first object that is not a script.
    fn not_a_script(document: &Document) -> Ref {
        let dom = document.dom();
        let mut stack: Vec<Ref> = dom.root_refs().to_vec();
        while let Some(referent) = stack.pop() {
            let instance = dom.get(referent).unwrap();
            if !is_script_class(instance.class()) {
                return referent;
            }
            stack.extend(instance.children().iter().copied());
        }
        panic!("only scripts");
    }

    #[test]
    fn the_frame_has_three_panes() {
        let document = document();
        let html = desk_screen(&document, Tab::Tree, "", 1);
        for id in [
            "id=\"tree\"",
            "id=\"tabs\"",
            "id=\"center\"",
            "id=\"props\"",
            "id=\"q\"",
        ] {
            assert!(html.contains(id), "{id} missing");
        }
        assert!(!html.contains("nav-bar"), "no phone navigation bar");
        assert!(!html.contains("class=\"fab"), "no floating button");
    }

    #[test]
    fn a_non_script_gets_the_sad_face() {
        let document = document();
        let other = not_a_script(&document);
        let html = desk_placeholder(&document, Some(other));
        assert!(html.contains("badge-icon sad"));
        let name = document.dom().get(other).unwrap().name().to_string();
        assert!(html.contains(&esc(&name)));
        let none = desk_placeholder(&document, None);
        assert!(!none.contains("sad"));
    }

    #[test]
    fn tabs_mark_the_shown_one() {
        let document = document();
        let scripts = crate::explorer::all_scripts(document.dom());
        let (first, second) = (scripts[0], scripts[1]);
        let html = desk_tabs(&document, &[first, second], Some(second));
        assert_eq!(html.matches("class=\"dtab").count(), 2);
        assert_eq!(html.matches("dtab st on").count(), 1);
        assert!(html.contains("id=\"ed-dirty\""));
        assert!(html.contains("data-act=\"tab-close\""));
        assert!(!desk_tabs(&document, &[first], None).contains("dtab st on"));
    }

    #[test]
    fn the_desktop_editor_has_no_key_row() {
        let html = desk_editor();
        assert!(html.contains("id=\"ta\""));
        assert!(html.contains("suggest pop"));
        assert!(!html.contains("id=\"keys\""));
    }
}
