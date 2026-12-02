//! The desktop layout (a computer's window): the Explorer at the left,
//! the open scripts in tabs in the middle, Properties at the right. The
//! phone layout is [`crate::ui`]'s; the pieces both share live there.

use std::fmt::Write;

use rbx_dom::Ref;

use crate::document::{is_script_class, Document};
use crate::explorer::path_names;
use crate::icons::{class_icon, icon, svg, symbols as s};
use crate::props::group_digits;
use crate::typecheck::Diag;
use crate::ui::{code_box, doc_titles, doc_toolbar, esc, find_bar, icon_btn, Tab};

/// The panel under the code (desktop): what the type checker found, or
/// the app's messages.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bottom {
    Problems,
    Output,
}

impl Bottom {
    pub fn key(self) -> &'static str {
        match self {
            Bottom::Problems => "problems",
            Bottom::Output => "output",
        }
    }

    pub fn from_key(key: &str) -> Option<Bottom> {
        match key {
            "problems" => Some(Bottom::Problems),
            "output" => Some(Bottom::Output),
            _ => None,
        }
    }
}

/// The document's bar on a computer: the place, undo and redo of object
/// edits, a search box that finds a script (Ctrl+P), format, save.
pub fn desk_bar(document: &Document) -> String {
    let mut out = String::new();
    out.push_str("<header class=\"top-bar has-sub desk-bar\"><div class=\"bar-side\">");
    out.push_str(&icon_btn(
        "close-doc",
        s::ARROW_BACK,
        tr!("Закрыть", "Close"),
        " on-surface",
    ));
    let initial = document
        .name()
        .chars()
        .find(|c| c.is_alphanumeric())
        .map_or('P', |c| c.to_ascii_uppercase());
    let _ = write!(
        out,
        "<button class=\"doc-badge st\" data-act=\"doc-menu\" aria-label=\"{}\">{}</button><div class=\"titles\" id=\"doc-titles\">{}</div>",
        tr!("Меню файла", "File menu"),
        esc(&initial.to_string()),
        doc_titles(document)
    );
    let _ = write!(
        out,
        "</div><button class=\"cmd st\" data-act=\"quick-open\" title=\"{t}\">{}<span class=\"cmd-t\" id=\"cmd-t\">{}</span><kbd>Ctrl P</kbd></button><div class=\"bar-side end\">",
        svg(s::SEARCH, "i xs"),
        tr!("Найти скрипт", "Find a script"),
        t = tr!("Найти скрипт по имени (Ctrl+P)", "Find a script by name (Ctrl+P)")
    );
    let _ = write!(out, "{}", trf!("<button class=\"icon-btn st\" id=\"doc-undo\" data-act=\"doc-undo\" aria-label=\"Отменить\" title=\"Отменить изменение объектов\"{}>{}</button><button class=\"icon-btn st\" id=\"doc-redo\" data-act=\"doc-redo\" aria-label=\"Повторить\" title=\"Повторить\"{}>{}</button>", "<button class=\"icon-btn st\" id=\"doc-undo\" data-act=\"doc-undo\" aria-label=\"Undo\" title=\"Undo an object change\"{}>{}</button><button class=\"icon-btn st\" id=\"doc-redo\" data-act=\"doc-redo\" aria-label=\"Redo\" title=\"Redo\"{}>{}</button>",
        if document.can_undo() { "" } else { " disabled" },
        icon(s::UNDO),
        if document.can_redo() { "" } else { " hidden" },
        icon(s::REDO)
    ));
    out.push_str(&icon_btn(
        "format",
        s::FORMAT_ALIGN,
        tr!(
            "Форматировать скрипт (Shift+Alt+F)",
            "Format the script (Shift+Alt+F)"
        ),
        "",
    ));
    let _ = write!(
        out,
        "<button class=\"btn filled has-icon st save-btn\" data-act=\"save\" title=\"{}\">{}<span>{}</span></button>",
        tr!("Сохранить (Ctrl+S)", "Save (Ctrl+S)"),
        svg(s::SAVE, "i"),
        tr!("Сохранить", "Save")
    );
    out.push_str(&icon_btn("doc-menu", s::MORE_VERT, tr!("Ещё", "More"), ""));
    out.push_str("</div></header>");
    out
}

fn activity(act: &str, glyph: &str, label: &str, on: bool, extra: &str) -> String {
    format!(
        "<button class=\"act-btn st{}\" data-act=\"{act}\" aria-label=\"{label}\" title=\"{label}\">{}{extra}</button>",
        if on { " on" } else { "" },
        svg(glyph, "i")
    )
}

/// The left pane's Explorer or script list (and its head's buttons).
fn left_pane(out: &mut String, tab: Tab, query: &str, script_count: usize, edited: usize) {
    let (tree_on, scripts_on) = match tab {
        Tab::Tree => (" on", ""),
        Tab::Scripts => ("", " on"),
    };
    let _ = write!(
        out,
        "<span class=\"pane-label\">{}</span>",
        match tab {
            Tab::Tree => tr!("Проводник", "Explorer"),
            Tab::Scripts => tr!("Скрипты", "Scripts"),
        }
    );
    let _ = write!(
        out,
        "<button class=\"seg st{tree_on}\" data-act=\"tab-tree\">{}{}</button>",
        svg(s::ACCOUNT_TREE, "i xs"),
        tr!("Проводник", "Explorer")
    );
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
}

/// The document screen's frame on a computer. The tree (or script list),
/// the tabs, the middle and the Properties panel are filled in after.
pub fn desk_screen(
    document: &Document,
    tab: Tab,
    query: &str,
    script_count: usize,
    bottom: Option<Bottom>,
    git: Option<(bool, usize)>,
) -> String {
    let git_on = git.is_some_and(|(on, _)| on);
    let mut out = String::new();
    out.push_str("<section class=\"screen desk\" data-screen=\"doc\">");
    out.push_str(&desk_bar(document));
    out.push_str("<div class=\"desk-body\" id=\"desk\">");
    // The activity bar (the IDE, Fluent and Material styles show it).
    let edited = document.edited_count();
    out.push_str("<nav class=\"activity\" id=\"activity\">");
    out.push_str(&activity(
        "tab-tree",
        s::ACCOUNT_TREE,
        tr!("Проводник", "Explorer"),
        tab == Tab::Tree && !git_on,
        "",
    ));
    out.push_str(&activity(
        "tab-scripts",
        s::CODE_BLOCKS,
        tr!("Скрипты", "Scripts"),
        tab == Tab::Scripts && !git_on,
        &if edited > 0 {
            format!("<span class=\"act-badge\">{edited}</span>")
        } else {
            String::new()
        },
    ));
    if let Some((on, changes)) = git {
        out.push_str(&activity(
            "tab-git",
            s::FORK,
            tr!("Git и GitHub", "Git and GitHub"),
            on,
            &if changes > 0 {
                format!("<span class=\"act-badge\">{changes}</span>")
            } else {
                String::new()
            },
        ));
    }
    out.push_str(&activity(
        "quick-open",
        s::SEARCH,
        tr!("Найти скрипт (Ctrl+P)", "Find a script (Ctrl+P)"),
        false,
        "",
    ));
    out.push_str(&activity(
        "bottom-problems",
        s::ERROR,
        tr!("Проблемы", "Problems"),
        bottom == Some(Bottom::Problems),
        "<span class=\"act-badge err\" id=\"act-diag\" hidden></span>",
    ));
    out.push_str(&activity(
        "bottom-output",
        s::TERMINAL,
        tr!("Вывод", "Output"),
        bottom == Some(Bottom::Output),
        "",
    ));
    out.push_str("<span class=\"grow\"></span>");
    out.push_str(&activity(
        "settings",
        s::SETTINGS,
        tr!("Настройки", "Settings"),
        false,
        "",
    ));
    out.push_str(
        "</nav><aside class=\"pane left-pane\" id=\"left-pane\"><div class=\"pane-head\">",
    );
    if git_on {
        let _ = write!(
            out,
            "<span class=\"pane-label git-label\">{}</span><span class=\"grow\"></span>{}</div><div class=\"scroll\" id=\"git-pane\"></div>",
            tr!("Git и GitHub", "Git and GitHub"),
            icon_btn("tab-tree", s::CLOSE, tr!("К проводнику", "Back to Explorer"), " sm")
        );
    } else {
        left_pane(&mut out, tab, query, script_count, edited);
    }
    out.push_str("</aside><div class=\"split\" data-split=\"left\"></div>");
    out.push_str("<main class=\"pane code-pane\"><div class=\"tabs-row\"><div class=\"tabs\" id=\"tabs\" role=\"tablist\"></div><div class=\"tab-tools\" id=\"tab-tools\"></div></div><nav class=\"crumbs\" id=\"crumbs\"></nav><div class=\"mid\" id=\"center\"></div>");
    let (problems_on, output_on) = match bottom {
        Some(Bottom::Problems) => (" on", ""),
        Some(Bottom::Output) => ("", " on"),
        None => ("", ""),
    };
    let _ = write!(
        out,
        "<section class=\"bottom\" id=\"bottom\"{}><div class=\"bottom-head\"><button class=\"btab st{problems_on}\" data-act=\"bottom-problems\">{}<span class=\"cnt\" id=\"bt-diag\"></span></button><button class=\"btab st{output_on}\" data-act=\"bottom-output\">{}</button><span class=\"grow\"></span>{}</div><div class=\"bottom-body\" id=\"bottom-body\"></div></section></main>",
        if bottom.is_none() { " hidden" } else { "" },
        tr!("Проблемы", "Problems"),
        tr!("Вывод", "Output"),
        icon_btn("bottom-close", s::CLOSE, tr!("Скрыть панель", "Hide the panel"), " sm")
    );
    let _ = write!(
        out,
        "<div class=\"split\" data-split=\"right\"></div><aside class=\"pane right-pane\"><div class=\"pane-head\"><span class=\"pane-title\">{}{}</span></div><div class=\"props\" id=\"props\"></div></aside></div>",
        svg(s::TUNE, "i xs"),
        tr!("Свойства", "Properties")
    );
    let _ = write!(
        out,
        "<footer class=\"status-bar\" id=\"status\"><span class=\"sb-item\" id=\"sb-state\">{}</span><button class=\"sb-item st\" data-act=\"bottom-problems\" id=\"sb-diag\">{}</button><span class=\"grow\"></span><span class=\"sb-item\" id=\"sb-pos\"></span><button class=\"sb-item st\" data-act=\"dialect-toggle\" id=\"sb-mode\" title=\"{}\">Luau</button></footer></section>",
        tr!("Готово", "Ready"),
        status_counts(0, 0),
        tr!(
            "Язык скрипта: Luau или Lua 5.5 (нажмите, чтобы переключить)",
            "Script language: Luau or Lua 5.5 (click to switch)"
        )
    );
    out
}

/// The status bar's error and warning counts.
pub fn status_counts(errors: usize, warnings: usize) -> String {
    format!(
        "<span class=\"sc e{}\">{}{errors}</span><span class=\"sc w{}\">{}{warnings}</span>",
        if errors > 0 { " on" } else { "" },
        svg(s::ERROR, "i xs"),
        if warnings > 0 { " on" } else { "" },
        svg(s::WARNING, "i xs")
    )
}

/// The shown script's place in the tree, and the function the caret is in.
pub fn crumbs(document: &Document, referent: Ref, scope: Option<&str>) -> String {
    let dom = document.dom();
    let names = path_names(dom, referent);
    let mut out = String::new();
    let last = names.len().saturating_sub(1);
    for (index, name) in names.iter().enumerate() {
        if index > 0 {
            out.push_str(&svg(s::CHEVRON_RIGHT, "i xs sep"));
        }
        if index == last {
            let (glyph, family) = dom
                .get(referent)
                .map_or((s::DESCRIPTION, crate::icons::Family::Script), |i| {
                    class_icon(i.class())
                });
            let _ = write!(
                out,
                "<span class=\"cr last\"><span class=\"ic {}\">{}</span>{}</span>",
                family.css(),
                svg(glyph, "i xs"),
                esc(name)
            );
        } else {
            let _ = write!(out, "<span class=\"cr\">{}</span>", esc(name));
        }
    }
    if let Some(scope) = scope {
        let _ = write!(
            out,
            "{}<span class=\"cr fn\">{}{}</span>",
            svg(s::CHEVRON_RIGHT, "i xs sep"),
            svg(s::K_FUNCTION, "i xs"),
            esc(scope)
        );
    }
    out
}

/// The Problems panel (or sheet): what the checker found, script by
/// script. `entries` are (script, its diagnostics).
pub fn problems_list(document: &Document, entries: &[(Ref, &[Diag])], note: &str) -> String {
    let dom = document.dom();
    let mut out = String::new();
    let total: usize = entries.iter().map(|(_, diags)| diags.len()).sum();
    if total == 0 {
        let _ = write!(
            out,
            "<div class=\"pr-empty\">{}{}</div>",
            svg(s::CHECK_CIRCLE, "i sm"),
            esc(if note.is_empty() {
                tr!("Проблем не найдено", "No problems found")
            } else {
                note
            })
        );
        return out;
    }
    for (referent, diags) in entries {
        if diags.is_empty() {
            continue;
        }
        let Some(instance) = dom.get(*referent) else {
            continue;
        };
        let (glyph, family) = class_icon(instance.class());
        let mut path = path_names(dom, *referent);
        path.pop();
        let _ = write!(
            out,
            "<div class=\"pr-head\"><span class=\"ic {}\">{}</span><b>{}</b><span class=\"pr-path\">{}</span><span class=\"cnt\">{}</span></div>",
            family.css(),
            svg(glyph, "i xs"),
            esc(instance.name()),
            esc(&path.join(" › ")),
            diags.len()
        );
        for diag in diags.iter() {
            let _ = write!(
                out,
                "<button class=\"pr st {}\" data-act=\"problem-go\" data-ref=\"{}\" data-key=\"{}:{}\">{}<span class=\"pm\">{}</span><span class=\"pk\">{}</span><span class=\"pq\">[{}, {}]</span></button>",
                if diag.error { "e" } else { "w" },
                referent.value(),
                diag.line,
                diag.col,
                svg(if diag.error { s::ERROR } else { s::WARNING }, "i xs"),
                esc(&diag.message.split_whitespace().collect::<Vec<_>>().join(" ")),
                esc(&diag.kind_label()),
                diag.line + 1,
                diag.col + 1
            );
        }
    }
    out
}

/// The Output panel: the app's messages, newest last.
pub fn output_list(log: &[String]) -> String {
    let mut out = String::from("<div class=\"out\">");
    for line in log {
        let _ = write!(out, "<div class=\"ol\">{}</div>", esc(line));
    }
    out.push_str("</div>");
    out
}

/// Ctrl+P: find a script by name and open it in a tab.
pub fn quick_open(document: &Document, scripts: &[Ref], query: &str) -> String {
    format!(
        "<div class=\"scrim\" data-act=\"dismiss\"></div><div class=\"quick\" role=\"dialog\"><label class=\"quick-field\"><span class=\"ic\">{}</span><input id=\"oq\" type=\"search\" autocomplete=\"off\" spellcheck=\"false\" placeholder=\"{}\" value=\"{}\"></label><div class=\"quick-list\" id=\"olist\">{}</div></div>",
        icon(s::SEARCH),
        tr!("Имя скрипта", "Script name"),
        esc(query),
        quick_list(document, scripts, query)
    )
}

/// The rows of [`quick_open`]: names that contain the query, those that
/// start with it first.
pub fn quick_list(document: &Document, scripts: &[Ref], query: &str) -> String {
    const LIMIT: usize = 60;
    let dom = document.dom();
    let query = query.trim().to_lowercase();
    let mut found: Vec<(usize, &str, Ref)> = scripts
        .iter()
        .filter_map(|referent| {
            let name = dom.get(*referent)?.name();
            let lower = name.to_lowercase();
            let rank = if query.is_empty() || lower.starts_with(&query) {
                0
            } else if lower.contains(&query) {
                1
            } else {
                return None;
            };
            Some((rank, name, *referent))
        })
        .collect();
    found.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.to_lowercase().cmp(&b.1.to_lowercase()))
    });
    let mut out = String::new();
    for (index, (_, name, referent)) in found.iter().take(LIMIT).enumerate() {
        let Some(instance) = dom.get(*referent) else {
            continue;
        };
        let (glyph, family) = class_icon(instance.class());
        let mut path = path_names(dom, *referent);
        path.pop();
        let _ = write!(
            out,
            "<button class=\"qo{}\" data-act=\"quick-go\" data-ref=\"{}\"><span class=\"ic {}\">{}</span><span class=\"qn\">{}</span><span class=\"qp\">{}</span>{}</button>",
            if index == 0 { " on" } else { "" },
            referent.value(),
            family.css(),
            icon(glyph),
            esc(name),
            esc(&path.join(" › ")),
            if document.is_edited(*referent) {
                "<i class=\"dot\"></i>"
            } else {
                ""
            }
        );
    }
    if out.is_empty() {
        out = format!(
            "<div class=\"qo-empty\">{}</div>",
            tr!("Ничего не нашлось", "Nothing found")
        );
    }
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
        let html = desk_screen(&document, Tab::Tree, "", 1, Some(Bottom::Problems), None);
        for id in [
            "id=\"tree\"",
            "id=\"tabs\"",
            "id=\"center\"",
            "id=\"props\"",
            "id=\"q\"",
            "id=\"activity\"",
            "id=\"crumbs\"",
            "id=\"bottom-body\"",
            "id=\"status\"",
            "id=\"doc-undo\"",
            "id=\"doc-titles\"",
        ] {
            assert!(html.contains(id), "{id} missing");
        }
        assert!(!html.contains("nav-bar"), "no phone navigation bar");
        assert!(!html.contains("class=\"fab"), "no floating button");
        assert!(!html.contains("tab-git"), "no Git without the Windows app");
        let closed = desk_screen(&document, Tab::Tree, "", 1, None, None);
        assert!(closed.contains("id=\"bottom\" hidden"));
        let git = desk_screen(&document, Tab::Tree, "", 1, None, Some((true, 3)));
        assert!(git.contains("id=\"git-pane\"") && !git.contains("id=\"tree\""));
        assert!(git.contains("data-act=\"tab-git\""));
    }

    #[test]
    fn problems_list_by_script() {
        let document = document();
        let script = crate::explorer::all_scripts(document.dom())[0];
        let diags = vec![Diag {
            line: 4,
            col: 2,
            end_line: 4,
            end_col: 6,
            error: true,
            lint: false,
            code: "1000".into(),
            message: "Type 'string' could not be converted into 'number'\nmore".into(),
        }];
        let html = problems_list(&document, &[(script, &diags)], "");
        assert!(html.contains("data-act=\"problem-go\""));
        assert!(html.contains("data-key=\"4:2\""));
        assert!(html.contains("[5, 3]"));
        // Every line of the message, on one line.
        assert!(html.contains("into 'number' more"));
        assert!(problems_list(&document, &[], "").contains("pr-empty"));
        let crumbs = crumbs(&document, script, Some("OnTouch"));
        assert!(crumbs.contains("cr fn"));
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
