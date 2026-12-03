//! Editing instances from the document screen: the sheet's actions, the
//! value dialogs, insert, clipboard, undo and redo (see [`crate::edit`]).

use rbx_dom::{Ref, Variant};
use rbx_reflection::ReflectionDatabase;
use web_sys::Element;

use super::{dom, App, Overlay, Screen};
use crate::document::is_script_class;
use crate::edit::Clipboard;
use crate::edit_ui;
use crate::explorer::all_scripts;
use crate::icons::symbols as s;
use crate::props::{self, Edit};
use crate::ui::{self, Tab};

/// What the open value dialog changes.
#[derive(Clone, Debug)]
pub(super) struct EditTarget {
    pub referent: Ref,
    /// The property's (or attribute's) name.
    pub key: String,
    pub edit: Edit,
    pub attribute: bool,
}

impl App {
    /// After any change made here: refresh what shows the document.
    /// `focus` is selected (and scrolled to) when given.
    pub(super) fn changed(&mut self, focus: Option<Ref>) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        self.explorer.rebuild(document.dom());
        self.scripts = all_scripts(document.dom());
        if let Some(referent) = focus.filter(|r| document.dom().get(*r).is_some()) {
            self.selected = Some(referent);
            self.explorer.reveal(document.dom(), referent);
        }
        let sheet = self.sheet_ref;
        if self.desktop && self.screen == Screen::Doc {
            self.desk_changed(focus);
            match sheet {
                Some(referent)
                    if self
                        .document
                        .as_ref()
                        .is_some_and(|d| d.dom().get(referent).is_some()) =>
                {
                    self.show_sheet(referent, false);
                }
                _ => self.close_overlay(),
            }
            return;
        }
        if self.screen == Screen::Editor {
            // The script may have been renamed or moved from its sheet.
            if let (Some(document), Some(editor)) = (self.document.as_ref(), self.editor.as_ref()) {
                if document.dom().get(editor.referent).is_some() {
                    dom::set_html("ed-titles", &ui::editor_titles(document, editor.referent));
                }
            }
        }
        if self.screen == Screen::Doc {
            self.remember_scroll();
            let overlay = self.overlay;
            self.render_doc();
            self.overlay = overlay;
            if let Some(index) = focus.and_then(|r| self.explorer.index_of(r)) {
                if self.tab == Tab::Tree {
                    let visible = dom::html_by_id("tree").is_some_and(|tree| {
                        let top = f64::from(tree.scroll_top());
                        let y = index as f64 * ui::row_height();
                        y >= top && y <= top + f64::from(tree.client_height()) - ui::row_height()
                    });
                    if !visible {
                        self.scroll_tree_to(index);
                    }
                }
            }
        }
        // The sheet shows the new values (or goes, with its object).
        match sheet {
            Some(referent)
                if self
                    .document
                    .as_ref()
                    .is_some_and(|d| d.dom().get(referent).is_some()) =>
            {
                self.show_sheet(referent, false);
            }
            _ => self.close_overlay(),
        }
    }

    /// The sheet of `referent`; `animate` slides it in.
    pub(super) fn show_sheet(&mut self, referent: Ref, animate: bool) {
        if self.desktop && self.screen == Screen::Doc {
            // The Properties panel is the sheet here: select the object.
            self.close_overlay();
            self.sheet_ref = Some(referent);
            if self.selected == Some(referent) {
                self.draw_props();
            } else {
                self.desk_select(referent);
            }
            return;
        }
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let label = self
            .clipboard
            .as_ref()
            .filter(|clipboard| !clipboard.is_empty())
            .map(|clipboard| format!("«{}»", clipboard.label()));
        let scroll = dom::by_id("sheet")
            .and_then(|sheet| sheet.query_selector(".body").ok().flatten())
            .map(|body| body.scroll_top());
        let mut html = ui::sheet(document, referent, label.as_deref());
        if !animate {
            html = still(&html);
        }
        dom::set_html("overlay", &html);
        if let (false, Some(top)) = (animate, scroll) {
            if let Some(body) =
                dom::by_id("sheet").and_then(|s| s.query_selector(".body").ok().flatten())
            {
                body.set_scroll_top(top);
            }
        }
        self.overlay = Overlay::Sheet;
        self.sheet_ref = Some(referent);
    }

    /// A dialog over the sheet (when one is open), which comes back after.
    fn edit_dialog(&mut self, html: &str) {
        let under = match (self.sheet_ref, self.document.as_ref()) {
            // On a computer the panel stays beside the dialog.
            _ if self.desktop && self.screen == Screen::Doc => String::new(),
            (Some(referent), Some(document)) if document.dom().get(referent).is_some() => {
                let label = self
                    .clipboard
                    .as_ref()
                    .filter(|clipboard| !clipboard.is_empty())
                    .map(|clipboard| format!("«{}»", clipboard.label()));
                still(&ui::sheet(document, referent, label.as_deref()))
            }
            _ => String::new(),
        };
        let sheet = self.sheet_ref;
        dom::set_html(
            "overlay",
            &format!(
                "{under}{}",
                html.replacen("class=\"scrim\"", "class=\"scrim over\"", 1)
            ),
        );
        self.overlay = Overlay::Dialog;
        self.sheet_ref = sheet;
        // Focus the first field, so the keyboard comes up.
        dom::timeout(60, || {
            if let Some(input) = dom::by_id("overlay")
                .and_then(|o| {
                    o.query_selector(".dialog input:not([type=color])")
                        .ok()
                        .flatten()
                })
                .and_then(|e| wasm_bindgen::JsCast::dyn_into::<web_sys::HtmlInputElement>(e).ok())
            {
                let _ = input.focus();
                input.select();
            }
        });
    }

    /// Dismissing a dialog: back to the sheet under it, if any.
    pub(super) fn dismiss(&mut self) {
        let sheet = self.sheet_ref;
        if self.overlay == Overlay::Dialog {
            if let Some(referent) = sheet {
                if self
                    .document
                    .as_ref()
                    .is_some_and(|d| d.dom().get(referent).is_some())
                {
                    self.edit_target = None;
                    self.show_sheet(referent, false);
                    return;
                }
            }
        }
        self.edit_target = None;
        self.close_overlay();
    }

    fn report(&mut self, result: Result<bool, String>, focus: Option<Ref>) {
        match result {
            Ok(true) => self.changed(focus),
            Ok(false) => self.dismiss(),
            Err(message) => self.field_error(&message),
        }
    }

    /// Shows `message` in the dialog, or as a snackbar without one.
    fn field_error(&mut self, message: &str) {
        if self.overlay == Overlay::Dialog && dom::by_id("perr").is_some() {
            dom::set_html("perr", &ui::esc(message));
            dom::set_hidden("perr", false);
        } else {
            self.snack(message);
        }
    }

    /// Handles the editing actions; `false` when `act` is not one of them.
    pub(super) fn edit_act(&mut self, act: &str, element: &Element, referent: Option<Ref>) -> bool {
        let key = element.get_attribute("data-key").unwrap_or_default();
        match act {
            "doc-undo" | "doc-redo" => {
                let Some(document) = self.document.as_mut() else {
                    return true;
                };
                let undo = act == "doc-undo";
                match if undo {
                    document.undo()
                } else {
                    document.redo()
                } {
                    Some(focus) => {
                        self.changed(focus);
                        self.snack(if undo {
                            tr!("Отменено", "Undone")
                        } else {
                            tr!("Повторено", "Redone")
                        });
                    }
                    None => self.snack(if undo {
                        tr!("Отменять нечего", "Nothing to undo")
                    } else {
                        tr!("Повторять нечего", "Nothing to redo")
                    }),
                }
            }
            "prop-bool" | "attr-bool" => {
                let (Some(referent), Some(document)) = (referent, self.document.as_mut()) else {
                    return true;
                };
                let result = if act == "attr-bool" {
                    let current = document
                        .dom()
                        .get(referent)
                        .and_then(|i| i.attributes().get(&key).cloned());
                    let on = matches!(current, Some(Variant::Bool(true)));
                    document.set_attribute(referent, &key, Some(Variant::Bool(!on)))
                } else {
                    let on = current_value(document.dom(), referent, &key)
                        .is_some_and(|(value, _)| matches!(value, Variant::Bool(true)));
                    document.set_property(referent, &key, Variant::Bool(!on))
                };
                self.report(result, None);
            }
            "prop" | "attr" => {
                if let Some(referent) = referent {
                    self.open_value_dialog(referent, &key, act == "attr");
                }
            }
            "prop-ok" => self.apply_value_dialog(),
            "prop-reset" => {
                let (Some(target), Some(document)) =
                    (self.edit_target.take(), self.document.as_mut())
                else {
                    return true;
                };
                let result = document.reset_property(target.referent, &target.key);
                self.report(result, None);
            }
            "prop-enum" => {
                let (Some(target), Some(document)) =
                    (self.edit_target.take(), self.document.as_mut())
                else {
                    return true;
                };
                let Ok(value) = key.parse::<u32>() else {
                    return true;
                };
                let result =
                    document.set_property(target.referent, &target.key, Variant::Enum(value));
                self.report(result, None);
            }
            "attr-del" => {
                let (Some(target), Some(document)) =
                    (self.edit_target.take(), self.document.as_mut())
                else {
                    return true;
                };
                let result = document.set_attribute(target.referent, &target.key, None);
                self.report(result, None);
            }
            "attr-add" => {
                if let Some(referent) = referent {
                    self.sheet_ref = Some(referent);
                    self.attr_kind = 0;
                    self.edit_dialog(&edit_ui::attribute_add_dialog("", 0));
                }
            }
            "attr-type" => {
                let name = dom::input("pn").map(|i| i.value()).unwrap_or_default();
                self.attr_kind = key.parse().unwrap_or(0);
                self.edit_dialog(&edit_ui::attribute_add_dialog(&name, self.attr_kind));
            }
            "attr-add-ok" => self.add_attribute(),
            "tag-add" => {
                if referent.is_some() {
                    self.sheet_ref = referent;
                    self.edit_dialog(&edit_ui::text_dialog(
                        s::NEW_LABEL,
                        tr!("Новый тег", "New tag"),
                        tr!("Тег", "Tag"),
                        "",
                        "tag-add-ok",
                    ));
                }
            }
            "tag-add-ok" => {
                let tag = dom::input("tx").map(|i| i.value()).unwrap_or_default();
                let tag = tag.trim().to_string();
                let (Some(referent), Some(document)) = (self.sheet_ref, self.document.as_mut())
                else {
                    return true;
                };
                let mut tags = tags_of(document.dom(), referent);
                if !tag.is_empty() && !tags.contains(&tag) {
                    tags.push(tag);
                }
                let result = document.set_tags(referent, &tags);
                match result {
                    Err(message) => self.snack(&message),
                    other => self.report(other, None),
                }
            }
            "tag-del" => {
                let (Some(referent), Some(document)) = (referent, self.document.as_mut()) else {
                    return true;
                };
                let tags: Vec<String> = tags_of(document.dom(), referent)
                    .into_iter()
                    .filter(|tag| *tag != key)
                    .collect();
                let result = document.set_tags(referent, &tags);
                self.report(result, None);
                self.snack(&trf!("Тег «{key}» убран", "Tag “{key}” removed"));
            }
            "rename" => {
                let (Some(referent), Some(document)) = (referent, self.document.as_ref()) else {
                    return true;
                };
                let name = document
                    .dom()
                    .get(referent)
                    .map(|i| i.name().to_string())
                    .unwrap_or_default();
                self.sheet_ref = Some(referent);
                self.edit_dialog(&edit_ui::text_dialog(
                    s::EDIT,
                    tr!("Переименовать", "Rename"),
                    tr!("Имя", "Name"),
                    &name,
                    "rename-ok",
                ));
            }
            "rename-ok" => {
                let name = dom::input("tx").map(|i| i.value()).unwrap_or_default();
                let (Some(referent), Some(document)) = (self.sheet_ref, self.document.as_mut())
                else {
                    return true;
                };
                let result = document.rename(referent, name.trim());
                match result {
                    Err(message) => self.snack(&message),
                    other => self.report(other, Some(referent)),
                }
            }
            "doc-insert" | "ins" => {
                let Some(document) = self.document.as_ref() else {
                    return true;
                };
                let parent = if act == "ins" {
                    referent
                } else {
                    self.selected
                        .filter(|r| document.dom().get(*r).is_some())
                        .or_else(|| document.default_parent())
                };
                self.insert_parent = parent;
                let name = parent
                    .and_then(|r| document.dom().get(r))
                    .map_or_else(|| document.name().to_string(), |i| i.name().to_string());
                if act == "ins" {
                    self.sheet_ref = referent;
                } else {
                    self.sheet_ref = None;
                }
                self.edit_dialog(&edit_ui::insert_dialog(&name, ""));
            }
            "ins-class" => self.insert_class(&key),
            "move" => {
                let (Some(referent), Some(document)) = (referent, self.document.as_ref()) else {
                    return true;
                };
                if let Err(message) =
                    document.can_move_to(referent, document.dom().parent(referent))
                {
                    self.snack(&message);
                    return true;
                }
                self.move_ref = Some(referent);
                self.sheet_ref = Some(referent);
                self.edit_dialog(&edit_ui::move_dialog(document, referent, ""));
                if let Some(input) = dom::input("mq") {
                    let _ = input.focus();
                }
            }
            "move-to" => {
                let Some(referent) = self.move_ref else {
                    return true;
                };
                let target = if key == "root" {
                    None
                } else {
                    match key.parse::<u32>() {
                        Ok(value) => Some(Ref::new(value)),
                        Err(_) => return true,
                    }
                };
                self.move_into(referent, target);
            }
            "dup" => {
                let (Some(referent), Some(document)) = (referent, self.document.as_mut()) else {
                    return true;
                };
                match document.duplicate(referent) {
                    Ok(copy) => {
                        self.sheet_ref = Some(copy);
                        self.changed(Some(copy));
                        self.snack(tr!("Дубликат создан", "Duplicate created"));
                    }
                    Err(message) => self.snack(&message),
                }
            }
            "copy-inst" | "cut" => {
                let (Some(referent), Some(document)) = (referent, self.document.as_mut()) else {
                    return true;
                };
                let clipboard = Clipboard::copy(document.dom(), &[referent]);
                let label = clipboard.label();
                self.clipboard = Some(clipboard);
                if act == "cut" {
                    if let Err(message) = document.delete(referent) {
                        self.snack(&message);
                        return true;
                    }
                    self.sheet_ref = None;
                    self.changed(None);
                    self.snack(&trf!("Вырезано: {label}", "Cut: {label}"));
                } else {
                    self.show_sheet(referent, false);
                    self.snack(&trf!("Скопировано: {label}", "Copied: {label}"));
                }
            }
            "paste" => {
                let (Some(document), Some(clipboard)) =
                    (self.document.as_mut(), self.clipboard.as_ref())
                else {
                    return true;
                };
                match document.paste(clipboard, referent) {
                    Ok(copies) => {
                        let first = copies.first().copied();
                        self.sheet_ref = None;
                        self.changed(first);
                        self.snack(&trf!(
                            "Вставлено: {}",
                            "Pasted: {}",
                            clipboard_label(&self.clipboard)
                        ));
                    }
                    Err(message) => self.snack(&message),
                }
            }
            "del" => {
                let (Some(referent), Some(document)) = (referent, self.document.as_mut()) else {
                    return true;
                };
                let name = document
                    .dom()
                    .get(referent)
                    .map(|i| i.name().to_string())
                    .unwrap_or_default();
                match document.delete(referent) {
                    Ok(()) => {
                        let parent = document.dom().parent(referent);
                        self.sheet_ref = None;
                        if self.selected == Some(referent) {
                            self.selected = None;
                        }
                        self.changed(None);
                        let _ = parent;
                        self.snack_action(
                            &trf!("Удалено: {name}", "Deleted: {name}"),
                            "doc-undo",
                            tr!("Отменить", "Undo"),
                        );
                    }
                    Err(message) => self.snack(&message),
                }
            }
            _ => return false,
        }
        true
    }

    fn open_value_dialog(&mut self, referent: Ref, key: &str, attribute: bool) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let dom = document.dom();
        let Some(instance) = dom.get(referent) else {
            return;
        };
        let (value, edit, stored) = if attribute {
            let Some(value) = instance.attributes().get(key).cloned() else {
                return;
            };
            let edit = match props::edit_for(&value, None) {
                Edit::None => Edit::Text,
                edit => edit,
            };
            (value, edit, true)
        } else if key == "Name" {
            (
                Variant::String(instance.name().to_string()),
                Edit::Text,
                true,
            )
        } else {
            let Some((value, stored)) = current_value(dom, referent, key) else {
                return;
            };
            let value_type = ReflectionDatabase::shared()
                .resolve_property(instance.class(), key)
                .map(|d| d.value_type.clone());
            (
                value.clone(),
                props::edit_for(&value, value_type.as_deref()),
                stored,
            )
        };
        let title = format!("{key} · {}", instance.name());
        self.sheet_ref = Some(referent);
        let html = match &edit {
            Edit::Enum(enum_name) => {
                let current = match value {
                    Variant::Enum(v) => Some(v),
                    _ => None,
                };
                edit_ui::enum_dialog(&title, enum_name, current, stored)
            }
            Edit::None => return,
            _ => edit_ui::value_dialog(
                &title,
                &edit,
                &value,
                attribute.then_some(key),
                stored && key != "Name",
            ),
        };
        self.edit_target = Some(EditTarget {
            referent,
            key: key.to_string(),
            edit,
            attribute,
        });
        self.edit_dialog(&html);
    }

    fn apply_value_dialog(&mut self) {
        let Some(target) = self.edit_target.clone() else {
            return;
        };
        let fields: Vec<String> = (0..target.edit.labels().len())
            .map(|index| {
                dom::input(&format!("pf{index}"))
                    .map(|input| input.value())
                    .unwrap_or_default()
            })
            .collect();
        let value = match props::parse(&target.edit, &fields) {
            Ok(value) => value,
            Err(message) => {
                self.field_error(&message);
                return;
            }
        };
        let Some(document) = self.document.as_mut() else {
            return;
        };
        let result = if target.attribute {
            // Attributes keep numbers as doubles.
            let value = match value {
                Variant::Int64(v) => Variant::Float64(v as f64),
                other => other,
            };
            let name = dom::input("pn")
                .map(|input| input.value().trim().to_string())
                .unwrap_or_else(|| target.key.clone());
            let renamed = if name != target.key {
                document.rename_attribute(target.referent, &target.key, &name)
            } else {
                Ok(false)
            };
            match renamed {
                Err(message) => Err(message),
                Ok(renamed) => document
                    .set_attribute(target.referent, &name, Some(value))
                    .map(|set| set || renamed),
            }
        } else {
            document.set_property(target.referent, &target.key, value)
        };
        if result.is_ok() {
            self.edit_target = None;
        }
        self.report(result, None);
    }

    fn add_attribute(&mut self) {
        let name = dom::input("pn")
            .map(|input| input.value().trim().to_string())
            .unwrap_or_default();
        let (Some(referent), Some(document)) = (self.sheet_ref, self.document.as_mut()) else {
            return;
        };
        if let Err(message) = crate::edit::valid_attribute_name(&name) {
            self.field_error(&message);
            return;
        }
        if document
            .dom()
            .get(referent)
            .is_some_and(|i| i.attributes().contains_key(&name))
        {
            self.field_error(&trf!(
                "атрибут «{name}» уже есть",
                "attribute “{name}” already exists"
            ));
            return;
        }
        let types = edit_ui::attribute_types();
        let (kind, _, value) = types.into_iter().nth(self.attr_kind).unwrap_or((
            "string",
            "",
            Variant::String(String::new()),
        ));
        match document.set_attribute(referent, &name, Some(value)) {
            Ok(_) => {
                self.changed(None);
                // Then its value (a new boolean starts out as false, which
                // its row toggles).
                if kind != "boolean" {
                    self.open_value_dialog(referent, &name, true);
                }
            }
            Err(message) => self.field_error(&message),
        }
    }

    /// Moves `referent` under `target` (a "move to" pick or a drop).
    pub(super) fn move_into(&mut self, referent: Ref, target: Option<Ref>) {
        let Some(document) = self.document.as_mut() else {
            return;
        };
        let place = target
            .and_then(|r| document.dom().get(r))
            .map_or_else(|| document.name().to_string(), |i| i.name().to_string());
        match document.move_to(referent, target) {
            Ok(moved) => {
                self.move_ref = None;
                self.sheet_ref = None;
                self.close_overlay();
                if moved {
                    self.changed(Some(referent));
                    self.snack(&trf!("Перемещено в «{place}»", "Moved to “{place}”"));
                } else {
                    self.snack(tr!("Объект уже здесь", "The object is already here"));
                }
            }
            Err(message) => self.snack(&message),
        }
    }

    fn insert_class(&mut self, class: &str) {
        let parent = self.insert_parent;
        let Some(document) = self.document.as_mut() else {
            return;
        };
        match document.insert(class, parent) {
            Ok(referent) => {
                self.sheet_ref = None;
                self.changed(Some(referent));
                if is_script_class(class) {
                    self.open_script(referent);
                } else {
                    self.show_sheet(referent, true);
                }
                self.snack(&trf!("Добавлено: {class}", "Added: {class}"));
            }
            Err(message) => self.snack(&message),
        }
    }

    /// The color picker moved: copy it into the R, G, B fields.
    pub(super) fn color_picked(&self) {
        let Some(hex) = dom::input("pc").map(|input| input.value()) else {
            return;
        };
        let hex = hex.trim_start_matches('#');
        if hex.len() != 6 {
            return;
        }
        for index in 0..3 {
            if let (Ok(byte), Some(input)) = (
                u8::from_str_radix(&hex[index * 2..index * 2 + 2], 16),
                dom::input(&format!("pf{index}")),
            ) {
                input.set_value(&byte.to_string());
            }
        }
    }

    /// Enter in a dialog field: what its main button does.
    pub(super) fn dialog_enter(&mut self, id: &str) -> bool {
        let act = match id {
            "tx" => dom::by_id("overlay")
                .and_then(|o| o.query_selector(".d-actions .filled").ok().flatten())
                .and_then(|b| b.get_attribute("data-act")),
            "pn" if dom::by_id("pf0").is_none() && self.edit_target.is_none() => {
                Some("attr-add-ok".into())
            }
            "iq" => {
                let first = dom::by_id("ilist")
                    .and_then(|list| list.query_selector("[data-key]").ok().flatten())
                    .and_then(|b| b.get_attribute("data-key"));
                if let Some(class) = first {
                    self.insert_class(&class);
                }
                return true;
            }
            _ if id == "pn" || id.starts_with("pf") => Some("prop-ok".into()),
            _ => None,
        };
        let Some(act) = act else {
            return false;
        };
        if let Some(element) = dom::by_id("overlay") {
            self.act(&act, &element);
        }
        true
    }
}

/// The value `key` has on the instance, stored or default, and whether it
/// is stored.
fn current_value(dom: &rbx_dom::WeakDom, referent: Ref, key: &str) -> Option<(Variant, bool)> {
    let instance = dom.get(referent)?;
    let (stored_key, value) = ReflectionDatabase::shared().stored_or_default(instance, key)?;
    let stored = instance.properties().contains_key(stored_key);
    Some((value.clone(), stored))
}

fn tags_of(dom: &rbx_dom::WeakDom, referent: Ref) -> Vec<String> {
    dom.get(referent)
        .map(|i| i.tags().iter().map(|t| t.to_string()).collect())
        .unwrap_or_default()
}

fn clipboard_label(clipboard: &Option<Clipboard>) -> String {
    clipboard.as_ref().map(Clipboard::label).unwrap_or_default()
}

/// The sheet's HTML without its slide-in.
fn still(html: &str) -> String {
    html.replacen("class=\"scrim\"", "class=\"scrim still\"", 1)
        .replacen("class=\"sheet\"", "class=\"sheet still\"", 1)
}
