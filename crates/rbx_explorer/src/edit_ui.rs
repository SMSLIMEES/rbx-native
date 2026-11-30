//! HTML for editing instances: the sheet's actions, attributes and tags,
//! and the dialogs that insert objects and change values.

use std::fmt::Write;

use rbx_dom::{Ref, Variant, WeakDom};
use rbx_reflection::ReflectionDatabase;

use crate::document::Document;
use crate::edit::insertable_classes;
use crate::icons::{class_icon, icon, svg, symbols as s};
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
    chip(&mut out, "ins", s::ADD_BOX, "Вставить объект", "");
    if let Some(label) = clipboard {
        chip(
            &mut out,
            "paste",
            s::CONTENT_PASTE,
            &format!("Вставить {label}"),
            "",
        );
    }
    if deletable {
        chip(&mut out, "rename", s::EDIT, "Переименовать", "");
        chip(&mut out, "dup", s::LIBRARY_ADD, "Дублировать", "");
        chip(&mut out, "copy-inst", s::CONTENT_COPY, "Копировать", "");
        chip(&mut out, "cut", s::CONTENT_CUT, "Вырезать", "");
        chip(&mut out, "del", s::DELETE, "Удалить", " danger");
    }
    out.push_str("</div>");
    out
}

/// The instance's attributes, each editable, and a row to add one.
pub fn attributes_group(dom: &WeakDom, referent: Ref) -> String {
    let r = referent.value();
    let mut out =
        String::from("<div class=\"group\"><div class=\"gh\">Атрибуты</div><div class=\"gb\">");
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
    let _ = write!(
        out,
        "<div class=\"prop ed st add def\" data-act=\"attr-add\" data-ref=\"{r}\">{}<span class=\"k\">Добавить атрибут</span></div></div></div>",
        svg(s::ADD, "i sm")
    );
    out
}

/// The instance's `CollectionService` tags as chips.
pub fn tags_group(dom: &WeakDom, referent: Ref) -> String {
    let r = referent.value();
    let mut out =
        String::from("<div class=\"group\"><div class=\"gh\">Теги</div><div class=\"gb tags\">");
    if let Some(instance) = dom.get(referent) {
        for tag in instance.tags() {
            let _ = write!(
                out,
                "<button class=\"chip st tagchip\" data-act=\"tag-del\" data-ref=\"{r}\" data-key=\"{}\" title=\"Убрать тег\">{}{}</button>",
                esc(tag),
                svg(s::SELL, "i"),
                esc(tag)
            );
        }
    }
    let _ = write!(
        out,
        "<button class=\"chip st\" data-act=\"tag-add\" data-ref=\"{r}\">{}Тег</button></div></div>",
        svg(s::NEW_LABEL, "i")
    );
    out
}

/// The class picker: a search field over [`insert_list`].
pub fn insert_dialog(parent: &str, query: &str) -> String {
    let body = format!(
        "<div class=\"t-body-s muted\">В «{}»</div><label class=\"field\"><input id=\"iq\" type=\"search\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Класс</span></label><div class=\"pick-list\" id=\"ilist\">{}</div>",
        esc(parent),
        esc(query),
        insert_list(query)
    );
    dialog(
        Some(s::ADD_BOX),
        "Вставить объект",
        &body,
        &[("dismiss", "Отмена", "text")],
    )
}

/// The classes matching `query`: the common ones first, then the rest.
pub fn insert_list(query: &str) -> String {
    let query = query.trim().to_lowercase();
    let mut out = String::new();
    let mut shown = 0;
    for class in insertable_classes() {
        if !query.is_empty() && !class.to_lowercase().contains(&query) {
            continue;
        }
        let (glyph, family) = class_icon(class);
        let _ = write!(
            out,
            "<button class=\"pick st\" data-act=\"ins-class\" data-key=\"{class}\"><span class=\"ic {}\">{}</span><span>{class}</span></button>",
            family.css(),
            icon(glyph)
        );
        shown += 1;
        if shown >= 80 {
            break;
        }
    }
    if shown == 0 {
        out.push_str(
            "<div class=\"t-body-s muted\" style=\"padding:12px 0\">Такого класса нет</div>",
        );
    }
    out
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
        &[("dismiss", "Отмена", "text"), (ok, "Готово", "filled")],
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
        let _ = write!(
            body,
            "<label class=\"field\"><input id=\"pn\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Имя атрибута</span></label>",
            esc(name)
        );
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
        let _ = write!(
            body,
            "<label class=\"color-pick\"><input id=\"pc\" type=\"color\" value=\"{hex}\"><span>Палитра</span></label>"
        );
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
        body.push_str(
            "<div class=\"t-body-s muted\">Число — это id ассета: 123 → rbxassetid://123</div>",
        );
    }
    body.push_str("<div class=\"field-error\" id=\"perr\" hidden></div>");
    let mut actions: Vec<(&str, &str, &str)> = Vec::new();
    if attribute.is_some() {
        actions.push(("attr-del", "Удалить", "text danger"));
    } else if can_reset {
        actions.push(("prop-reset", "По умолчанию", "text"));
    }
    actions.push(("dismiss", "Отмена", "text"));
    actions.push(("prop-ok", "Готово", "filled"));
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
        actions.push(("prop-reset", "По умолчанию", "text"));
    }
    actions.push(("dismiss", "Отмена", "text"));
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
        ("string", "Текст", Variant::String(String::new())),
        ("number", "Число", Variant::Float64(0.0)),
        ("boolean", "Да/нет", Variant::Bool(false)),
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
    let mut body = format!(
        "<label class=\"field\"><input id=\"pn\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\" value=\"{}\"><span class=\"lbl\">Имя</span></label><div class=\"type-chips\">",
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
        "Новый атрибут",
        &body,
        &[
            ("dismiss", "Отмена", "text"),
            ("attr-add-ok", "Добавить", "filled"),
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
