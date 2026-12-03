//! HTML for editing instances: the sheet's actions, attributes and tags,
//! and the dialogs that insert objects and change values.

use std::fmt::Write;

use rbx_dom::{Ref, Variant, WeakDom};
use rbx_reflection::ReflectionDatabase;

use crate::document::Document;
use crate::edit::{insertable_classes, COMMON_CLASSES};
use crate::icons::{class_icon, icon, svg, symbols as s, Family};
use crate::props::{self, Edit};
use crate::ui::{dialog, esc, property_row};

/// The editing chips under the sheet's buttons.
pub fn sheet_actions(document: &Document, referent: Ref, clipboard: Option<&str>) -> String {
    let r = referent.value();
    let deletable = document.can_delete(referent);
    let mut out = String::from("<div class=\"chip-row edit-row\">");
    let chip = |out: &mut String, act: &str, path: &str, label: &str, extra: &str| {
        let _ = write!(
            out,
            "<button class=\"chip assist st{extra}\" data-act=\"{act}\" data-ref=\"{r}\">{}{}</button>",
            icon(path),
            esc(label)
        );
    };
    chip(
        &mut out,
        "ins",
        s::ADD_BOX,
        tr!("Вставить объект", "Insert object"),
        "",
    );
    if let Some(label) = clipboard {
        chip(
            &mut out,
            "paste",
            s::CONTENT_PASTE,
            &trf!("Вставить {label}", "Insert {label}"),
            "",
        );
    }
    if deletable {
        chip(
            &mut out,
            "rename",
            s::EDIT,
            tr!("Переименовать", "Rename"),
            "",
        );
        chip(
            &mut out,
            "move",
            s::DRIVE_FILE_MOVE,
            tr!("Переместить", "Move"),
            "",
        );
        chip(
            &mut out,
            "dup",
            s::LIBRARY_ADD,
            tr!("Дублировать", "Duplicate"),
            "",
        );
        chip(
            &mut out,
            "copy-inst",
            s::CONTENT_COPY,
            tr!("Копировать", "Copy"),
            "",
        );
        chip(&mut out, "cut", s::CONTENT_CUT, tr!("Вырезать", "Cut"), "");
        chip(
            &mut out,
            "del",
            s::DELETE,
            tr!("Удалить", "Delete"),
            " danger",
        );
    }
    out.push_str("</div>");
    out
}

/// The instance's attributes, each editable, and a row to add one.
pub fn attributes_group(dom: &WeakDom, referent: Ref) -> String {
    let r = referent.value();
    let mut out = String::from(tr!(
        "<div class=\"group\"><div class=\"gh\">Атрибуты</div><div class=\"gb\">",
        "<div class=\"group\"><div class=\"gh\">Attributes</div><div class=\"gb\">"
    ));
    for property in props::attributes(dom, referent) {
        // Enum attributes can still be renamed or removed.
        let property = props::Property {
            edit: if property.edit == Edit::None {
                Edit::Text
            } else {
                property.edit
            },
            ..property
        };
        out.push_str(&property_row(r, &property, "attr"));
    }
    let _ = write!(out, "{}", trf!("<div class=\"prop ed st add def\" data-act=\"attr-add\" data-ref=\"{r}\">{}<span class=\"k\">Добавить атрибут</span></div></div></div>", "<div class=\"prop ed st add def\" data-act=\"attr-add\" data-ref=\"{r}\">{}<span class=\"k\">Add attribute</span></div></div></div>",
        svg(s::ADD, "i sm")
    ));
    out
}

/// The instance's `CollectionService` tags as chips.
pub fn tags_group(dom: &WeakDom, referent: Ref) -> String {
    let r = referent.value();
    let mut out = String::from(tr!(
        "<div class=\"group\"><div class=\"gh\">Теги</div><div class=\"gb tags\">",
        "<div class=\"group\"><div class=\"gh\">Tags</div><div class=\"gb tags\">"
    ));
    if let Some(instance) = dom.get(referent) {
        for tag in instance.tags() {
            let _ = write!(out, "{}", trf!("<button class=\"chip st tagchip\" data-act=\"tag-del\" data-ref=\"{r}\" data-key=\"{}\" title=\"Убрать тег\">{}{}</button>", "<button class=\"chip st tagchip\" data-act=\"tag-del\" data-ref=\"{r}\" data-key=\"{}\" title=\"Remove tag\">{}{}</button>",
                esc(tag),
                svg(s::SELL, "i"),
                esc(tag)
            ));
        }
    }
    let _ = write!(out, "{}", trf!("<button class=\"chip st\" data-act=\"tag-add\" data-ref=\"{r}\">{}Тег</button></div></div>", "<button class=\"chip st\" data-act=\"tag-add\" data-ref=\"{r}\">{}Tag</button></div></div>",
        svg(s::NEW_LABEL, "i")
    ));
    out
}

/// The class picker: a search field over [`insert_list`].
pub fn insert_dialog(parent: &str, query: &str) -> String {
    let body = trf!("<div class=\"t-body-s muted\">В «{}»</div><label class=\"field\"><input id=\"iq\" type=\"search\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Класс</span></label><div class=\"pick-list\" id=\"ilist\">{}</div>", "<div class=\"t-body-s muted\">Into “{}”</div><label class=\"field\"><input id=\"iq\" type=\"search\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Class</span></label><div class=\"pick-list\" id=\"ilist\">{}</div>",
        esc(parent),
        esc(query),
        insert_list(query)
    );
    dialog(
        Some(s::ADD_BOX),
        tr!("Вставить объект", "Insert object"),
        &body,
        &[("dismiss", tr!("Отмена", "Cancel"), "text")],
    )
}

/// Which heading of the insert picker a class goes under.
fn family_heading(family: Family) -> (usize, &'static str) {
    match family {
        Family::Part => (0, tr!("Детали и модели", "Parts and models")),
        Family::Script | Family::LocalScript | Family::Module => (1, tr!("Скрипты", "Scripts")),
        Family::Gui => (2, tr!("Интерфейс", "Interface")),
        Family::Value => (3, tr!("Значения и события", "Values and events")),
        Family::Effect => (4, tr!("Свет, звук и эффекты", "Light, sound and effects")),
        Family::Container | Family::Service => (5, tr!("Контейнеры", "Containers")),
        Family::Other => (6, tr!("Прочее", "Other")),
    }
}

/// The classes matching `query`. With no query, every class an insert can
/// make: the common ones first, then the rest grouped like Studio's
/// "Insert Object" (parts, scripts, GUI…), each group by name.
pub fn insert_list(query: &str) -> String {
    let query = query.trim().to_lowercase();
    let mut out = String::new();
    let item = |out: &mut String, class: &str| {
        let (glyph, family) = class_icon(class);
        let _ = write!(
            out,
            "<button class=\"pick st\" data-act=\"ins-class\" data-key=\"{class}\"><span class=\"ic {}\">{}</span><span>{class}</span></button>",
            family.css(),
            icon(glyph)
        );
    };
    let head = |out: &mut String, title: &str, count: usize| {
        let _ = write!(
            out,
            "<div class=\"pick-head\">{}<span class=\"n\">{count}</span></div>",
            esc(title)
        );
    };
    if !query.is_empty() {
        let found: Vec<&String> = insertable_classes()
            .iter()
            .filter(|class| class.to_lowercase().contains(&query))
            .collect();
        if found.is_empty() {
            out.push_str(tr!(
                "<div class=\"t-body-s muted\" style=\"padding:12px 0\">Такого класса нет</div>",
                "<div class=\"t-body-s muted\" style=\"padding:12px 0\">No such class</div>"
            ));
        }
        for class in found {
            item(&mut out, class);
        }
        return out;
    }
    let all = insertable_classes();
    let common: Vec<&String> = all
        .iter()
        .filter(|class| COMMON_CLASSES.contains(&class.as_str()))
        .collect();
    head(
        &mut out,
        tr!("Часто используемые", "Frequently used"),
        common.len(),
    );
    for class in &common {
        item(&mut out, class);
    }
    let mut groups: Vec<(usize, &'static str, Vec<&String>)> = Vec::new();
    for class in all
        .iter()
        .filter(|class| !COMMON_CLASSES.contains(&class.as_str()))
    {
        let (order, title) = family_heading(class_icon(class).1);
        match groups.iter_mut().find(|(o, _, _)| *o == order) {
            Some((_, _, list)) => list.push(class),
            None => groups.push((order, title, vec![class])),
        }
    }
    groups.sort_by_key(|(order, _, _)| *order);
    for (_, title, list) in groups {
        head(&mut out, title, list.len());
        for class in list {
            item(&mut out, class);
        }
    }
    out
}

/// "Move to…": where `referent` can go, as a list to tap. With no query
/// the services and two levels under them; a search reaches everything.
pub fn move_dialog(document: &Document, referent: Ref, query: &str) -> String {
    let name = document
        .dom()
        .get(referent)
        .map(|instance| instance.name().to_string())
        .unwrap_or_default();
    let body = trf!("<div class=\"t-body-s muted\">Куда переместить «{}» вместе со всем, что внутри</div><label class=\"field\"><input id=\"mq\" type=\"search\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Поиск объекта</span></label><div class=\"pick-list\" id=\"mlist\">{}</div>", "<div class=\"t-body-s muted\">Where to move “{}” with everything inside it</div><label class=\"field\"><input id=\"mq\" type=\"search\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Find an object</span></label><div class=\"pick-list\" id=\"mlist\">{}</div>",
        esc(&name),
        esc(query),
        move_list(document, referent, query)
    );
    dialog(
        Some(s::DRIVE_FILE_MOVE),
        tr!("Переместить", "Move"),
        &body,
        &[("dismiss", tr!("Отмена", "Cancel"), "text")],
    )
}

/// The rows of [`move_dialog`].
pub fn move_list(document: &Document, referent: Ref, query: &str) -> String {
    const LIMIT: usize = 400;
    let query = query.trim().to_lowercase();
    let dom = document.dom();
    let current = dom.parent(referent);
    let mut out = String::new();
    let mut shown = 0;
    let mut more = false;
    for (target, depth) in document.move_targets(referent) {
        let (label, class) = match target.and_then(|r| dom.get(r)) {
            Some(instance) => (instance.name().to_string(), instance.class().to_string()),
            None if target.is_none() => (document.name().to_string(), String::new()),
            None => continue,
        };
        if query.is_empty() {
            if depth > 2 {
                continue;
            }
        } else if !label.to_lowercase().contains(&query) && !class.to_lowercase().contains(&query) {
            continue;
        }
        if shown >= LIMIT {
            more = true;
            break;
        }
        shown += 1;
        let (glyph, family) = if class.is_empty() {
            (s::DESCRIPTION, Family::Container)
        } else {
            class_icon(&class)
        };
        let here = target == current;
        let key = target.map_or_else(|| "root".to_string(), |r| r.value().to_string());
        // A search shows where each match lives instead of indenting.
        let (indent, sub) = if query.is_empty() {
            (depth * 16, String::new())
        } else {
            (0, target.map(|r| path_of(dom, r)).unwrap_or_default())
        };
        let _ = write!(
            out,
            "<button class=\"pick st{}\" data-act=\"move-to\" data-key=\"{key}\" style=\"padding-left:{}px\"{}><span class=\"ic {}\">{}</span><span class=\"pt\"><span>{}</span>{}</span>{}</button>",
            if here { " here" } else { "" },
            8 + indent,
            if here { " disabled" } else { "" },
            family.css(),
            icon(glyph),
            esc(&label),
            if sub.is_empty() {
                String::new()
            } else {
                format!("<span class=\"ps\">{}</span>", esc(&sub))
            },
            if here {
                tr!("<span class=\"ps\">сейчас здесь</span>", "<span class=\"ps\">here now</span>")
            } else {
                ""
            }
        );
    }
    if shown == 0 {
        out.push_str(tr!(
            "<div class=\"t-body-s muted\" style=\"padding:12px 0\">Ничего не нашлось</div>",
            "<div class=\"t-body-s muted\" style=\"padding:12px 0\">Nothing found</div>"
        ));
    } else if more {
        out.push_str(tr!("<div class=\"t-body-s muted\" style=\"padding:12px 0\">Показаны не все — уточните поиск</div>", "<div class=\"t-body-s muted\" style=\"padding:12px 0\">Not all are shown — refine the search</div>"));
    } else if query.is_empty() {
        out.push_str(tr!("<div class=\"t-body-s muted\" style=\"padding:12px 0\">Объекты глубже — через поиск</div>", "<div class=\"t-body-s muted\" style=\"padding:12px 0\">Deeper objects — use the search</div>"));
    }
    out
}

/// "Workspace › Map", the ancestors of `referent` (itself excluded).
fn path_of(dom: &WeakDom, referent: Ref) -> String {
    let mut names = Vec::new();
    let mut at = dom.parent(referent);
    while let Some(ancestor) = at {
        if let Some(instance) = dom.get(ancestor) {
            names.push(instance.name().to_string());
        }
        at = dom.parent(ancestor);
    }
    names.reverse();
    names.join(" › ")
}

/// A dialog with one text field (`id`), for names and tags.
pub fn text_dialog(icon_path: &str, title: &str, label: &str, value: &str, ok: &str) -> String {
    let body = format!(
        "<label class=\"field\"><input id=\"tx\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" enterkeyhint=\"done\" value=\"{}\"><span class=\"lbl\">{}</span></label>",
        esc(value),
        esc(label)
    );
    dialog(
        Some(icon_path),
        title,
        &body,
        &[
            ("dismiss", tr!("Отмена", "Cancel"), "text"),
            (ok, tr!("Готово", "Done"), "filled"),
        ],
    )
}

/// The editor of a value: one field per part of it (see [`Edit::labels`]),
/// a colour picker for colours, and for an attribute its name.
pub fn value_dialog(
    title: &str,
    edit: &Edit,
    value: &Variant,
    attribute: Option<&str>,
    can_reset: bool,
) -> String {
    let mut body = String::new();
    if let Some(name) = attribute {
        let _ = write!(body, "{}", trf!("<label class=\"field\"><input id=\"pn\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Имя атрибута</span></label>", "<label class=\"field\"><input id=\"pn\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Attribute name</span></label>",
            esc(name)
        ));
    }
    let fields = props::fields(value);
    if *edit == Edit::Color {
        let hex = fields
            .iter()
            .map(|channel| channel.parse::<u8>().unwrap_or(0))
            .fold(String::from("#"), |mut hex, byte| {
                let _ = write!(hex, "{byte:02x}");
                hex
            });
        let _ = write!(body, "{}", trf!("<button class=\"color-pick st\" data-act=\"pick-color\" data-key=\"pc\"><i class=\"tok-sw\" id=\"pc-sw\" style=\"--sw:{hex}\"></i><input id=\"pc\" type=\"hidden\" value=\"{hex}\"><span>Палитра</span></button>", "<button class=\"color-pick st\" data-act=\"pick-color\" data-key=\"pc\"><i class=\"tok-sw\" id=\"pc-sw\" style=\"--sw:{hex}\"></i><input id=\"pc\" type=\"hidden\" value=\"{hex}\"><span>Palette</span></button>"
        ));
    }
    let labels = edit.labels();
    let grid = labels.len() > 1;
    if grid {
        body.push_str("<div class=\"field-grid\">");
    }
    let numeric = !matches!(edit, Edit::Text | Edit::Content);
    for (index, label) in labels.iter().enumerate() {
        let _ = write!(
            body,
            "<label class=\"field\"><input id=\"pf{index}\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\"{} value=\"{}\"><span class=\"lbl\">{}</span></label>",
            if numeric {
                " inputmode=\"decimal\""
            } else {
                ""
            },
            esc(fields.get(index).map_or("", String::as_str)),
            esc(label)
        );
    }
    if grid {
        body.push_str("</div>");
    }
    if *edit == Edit::Content {
        body.push_str(tr!(
            "<div class=\"t-body-s muted\">Число — это id ассета: 123 → rbxassetid://123</div>",
            "<div class=\"t-body-s muted\">A number is an asset id: 123 → rbxassetid://123</div>"
        ));
    }
    body.push_str("<div class=\"field-error\" id=\"perr\" hidden></div>");
    let mut actions: Vec<(&str, &str, &str)> = Vec::new();
    if attribute.is_some() {
        actions.push(("attr-del", tr!("Удалить", "Delete"), "text danger"));
    } else if can_reset {
        actions.push(("prop-reset", tr!("По умолчанию", "Default"), "text"));
    }
    actions.push(("dismiss", tr!("Отмена", "Cancel"), "text"));
    actions.push(("prop-ok", tr!("Готово", "Done"), "filled"));
    dialog(None, title, &body, &actions)
}

/// The items of enum `enum_name`, the current one marked.
pub fn enum_dialog(title: &str, enum_name: &str, current: Option<u32>, can_reset: bool) -> String {
    let mut body = String::from("<div class=\"pick-list\">");
    for (name, value) in ReflectionDatabase::shared()
        .enum_items(enum_name)
        .unwrap_or_default()
    {
        let _ = write!(
            body,
            "<button class=\"opt st\" data-act=\"prop-enum\" data-key=\"{value}\"><span class=\"radio{}\"></span><span>{}</span></button>",
            if current == Some(*value) { " on" } else { "" },
            esc(name)
        );
    }
    body.push_str("</div>");
    let mut actions: Vec<(&str, &str, &str)> = Vec::new();
    if can_reset {
        actions.push(("prop-reset", tr!("По умолчанию", "Default"), "text"));
    }
    actions.push(("dismiss", tr!("Отмена", "Cancel"), "text"));
    dialog(None, title, &body, &actions)
}

/// The kinds of value a new attribute can hold: id, label, and the value
/// it starts with.
pub fn attribute_types() -> Vec<(&'static str, &'static str, Variant)> {
    use rbx_dom::{CFrameData, Color3Data, NumberRange, UDim, UDim2, Vector2Data, Vector3Data};
    let zero3 = Vector3Data {
        x: 0.0,
        y: 0.0,
        z: 0.0,
    };
    vec![
        (
            "string",
            tr!("Текст", "Text"),
            Variant::String(String::new()),
        ),
        ("number", tr!("Число", "Number"), Variant::Float64(0.0)),
        ("boolean", tr!("Да/нет", "Yes/no"), Variant::Bool(false)),
        ("Vector3", "Vector3", Variant::Vector3(zero3)),
        (
            "Vector2",
            "Vector2",
            Variant::Vector2(Vector2Data { x: 0.0, y: 0.0 }),
        ),
        (
            "Color3",
            "Color3",
            Variant::Color3(Color3Data {
                r: 1.0,
                g: 1.0,
                b: 1.0,
            }),
        ),
        (
            "UDim2",
            "UDim2",
            Variant::UDim2(UDim2 {
                x: UDim {
                    scale: 0.0,
                    offset: 0,
                },
                y: UDim {
                    scale: 0.0,
                    offset: 0,
                },
            }),
        ),
        (
            "UDim",
            "UDim",
            Variant::UDim(UDim {
                scale: 0.0,
                offset: 0,
            }),
        ),
        (
            "CFrame",
            "CFrame",
            Variant::CFrame(CFrameData {
                position: zero3,
                rotation: [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            }),
        ),
        (
            "NumberRange",
            "NumberRange",
            Variant::NumberRange(NumberRange { min: 0.0, max: 1.0 }),
        ),
    ]
}

/// A new attribute: its name and kind.
pub fn attribute_add_dialog(name: &str, kind: usize) -> String {
    let mut body = trf!("<label class=\"field\"><input id=\"pn\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Имя</span></label><div class=\"type-chips\">", "<label class=\"field\"><input id=\"pn\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Name</span></label><div class=\"type-chips\">",
        esc(name)
    );
    for (index, (_, label, _)) in attribute_types().iter().enumerate() {
        let _ = write!(
            body,
            "<button class=\"chip st{}\" data-act=\"attr-type\" data-key=\"{index}\">{}{label}</button>",
            if index == kind { " selected" } else { "" },
            if index == kind { icon(s::CHECK) } else { String::new() }
        );
    }
    body.push_str("</div><div class=\"field-error\" id=\"perr\" hidden></div>");
    dialog(
        Some(s::DATA_OBJECT),
        tr!("Новый атрибут", "New attribute"),
        &body,
        &[
            ("dismiss", tr!("Отмена", "Cancel"), "text"),
            ("attr-add-ok", tr!("Добавить", "Add"), "filled"),
        ],
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_list_filters_and_starts_with_common_classes() {
        let all = insert_list("");
        let part = all.find("data-key=\"Part\"").unwrap();
        let script = all.find("data-key=\"Script\"").unwrap();
        assert!(part < 2000 && script < 6000, "common classes first");
        let parts = insert_list("remote");
        assert!(parts.contains("RemoteEvent") && !parts.contains("data-key=\"Part\""));
        assert!(insert_list("zzzz").contains("нет"));
        // Services are not offered.
        assert!(!insert_list("Workspace").contains("data-key=\"Workspace\""));
        // Nothing is cut off: every insertable class is in the full list.
        assert_eq!(
            all.matches("data-act=\"ins-class\"").count(),
            insertable_classes().len()
        );
        assert!(insertable_classes().len() > 200);
        assert!(all.contains("Прочее") && all.contains("Интерфейс"));
    }

    #[test]
    fn move_list_skips_the_object_itself() {
        let mut dom = WeakDom::new();
        let workspace = dom.new_instance("Workspace", "Workspace", None);
        let model = dom.new_instance("Model", "Car", Some(workspace));
        dom.new_instance("Part", "Wheel", Some(model));
        dom.new_instance("Folder", "Bin", Some(workspace));
        dom.new_instance("ReplicatedStorage", "ReplicatedStorage", None);
        let document = Document::open("p.rbxl", &rbx_binary::serialize(&dom).unwrap()).unwrap();
        let ws = document.dom().root_refs()[0];
        let car = document.dom().get(ws).unwrap().children()[0];
        let html = move_list(&document, car, "");
        assert!(html.contains("Bin") && html.contains("ReplicatedStorage"));
        assert!(!html.contains("Wheel") && !html.contains(">Car<"));
        assert!(html.contains("сейчас здесь"));
        let found = move_list(&document, car, "bin");
        assert!(found.contains("Workspace") && !found.contains("ReplicatedStorage"));
    }

    #[test]
    fn value_dialog_fills_the_fields() {
        let html = value_dialog(
            "Size",
            &Edit::Vector3,
            &Variant::Vector3(rbx_dom::Vector3Data {
                x: 4.0,
                y: 1.0,
                z: 2.0,
            }),
            None,
            true,
        );
        assert!(html.contains("id=\"pf2\"") && html.contains("value=\"2\""));
        assert!(html.contains("prop-reset"));
        let color = value_dialog(
            "Color",
            &Edit::Color,
            &Variant::Color3(rbx_dom::Color3Data {
                r: 1.0,
                g: 0.5,
                b: 0.0,
            }),
            Some("Tint"),
            false,
        );
        assert!(color.contains("#ff8000") && color.contains("attr-del"));
    }
}
