//! The desktop layout's behaviour (see [`crate::desk_ui`]): the Explorer,
//! script tabs and Properties side by side; renaming in the tree with a
//! double-click; moving objects by dragging them with the mouse; the
//! suggestions as a list at the caret.

use rbx_dom::Ref;
use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, MouseEvent};

use super::editor::Editor;
use super::{dom, row_height, App, Screen};
use crate::complete::api::Api;
use crate::desk_ui;
use crate::document::is_script_class;
use crate::ui;

/// The narrowest window that gets three panes; below it a computer gets
/// the phone layout too.
const MIN_WIDTH: f64 = 900.0;

/// Pixels the mouse must travel with the button down before a press on a
/// tree row becomes a drag.
const DRAG_SLOP: i32 = 5;

/// Whether this window should use the desktop layout: a mouse (or the
/// Windows app, which says so through `window.RBX_DESKTOP`) and room for
/// three panes. `?desktop` / `?mobile` in the address force one.
pub(super) fn wants_desktop() -> bool {
    let window = dom::window();
    let search = window.location().search().unwrap_or_default();
    if search.contains("mobile") {
        return false;
    }
    if search.contains("desktop") {
        return true;
    }
    let host = js_sys::Reflect::get(&window, &"RBX_DESKTOP".into())
        .ok()
        .and_then(|value| value.as_bool())
        == Some(true);
    let mouse = window
        .match_media("(hover: hover) and (pointer: fine)")
        .ok()
        .flatten()
        .is_some_and(|query| query.matches());
    let width = window
        .inner_width()
        .ok()
        .and_then(|width| width.as_f64())
        .unwrap_or(0.0);
    (host || mouse) && width >= MIN_WIDTH
}

/// A mouse gesture in progress on the desktop layout.
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Gesture {
    None,
    /// The button went down on a tree row, here; not yet a drag.
    Press(Ref, i32, i32),
    /// A tree row is being dragged.
    Drag(Ref),
    /// A pane's edge is being dragged: left or right pane, the pointer's
    /// start and the pane's width then.
    Resize(bool, i32, f64),
}

fn row_element(referent: Ref) -> Option<Element> {
    dom::by_id("spacer")?
        .query_selector(&format!(".node[data-ref=\"{}\"]", referent.value()))
        .ok()
        .flatten()
}

/// The tree row (and its instance) at a point of the window.
fn row_at(x: i32, y: i32) -> Option<(Element, Ref)> {
    let element = dom::document().element_from_point(x as f32, y as f32)?;
    let row = element.closest(".node[data-ref]").ok().flatten()?;
    let referent = row.get_attribute("data-ref")?.parse::<u32>().ok()?;
    Some((row, Ref::new(referent)))
}

/// Removes `class` from every tree row that has it.
fn clear_class(class: &str) {
    while let Some(element) = dom::document()
        .query_selector(&format!(".node.{class}"))
        .ok()
        .flatten()
    {
        let _ = element.class_list().remove_1(class);
    }
}

impl App {
    /// Re-reads which layout fits the window; re-renders when it changed.
    pub(super) fn update_layout(&mut self) -> bool {
        let desktop = wants_desktop();
        if desktop == self.desktop {
            return false;
        }
        self.renaming = None;
        self.end_gesture();
        self.remember_view();
        self.desktop = desktop;
        ui::set_desktop(desktop);
        self.drawn_rows = (usize::MAX, 0);
        match self.screen {
            Screen::Editor if desktop => {
                // The script on screen becomes a tab.
                if let Some(referent) = self.editor.as_ref().map(|editor| editor.referent) {
                    self.selected = Some(referent);
                    if !self.tabs.contains(&referent) {
                        self.tabs.push(referent);
                    }
                }
                self.close_overlay();
                self.screen = Screen::Doc;
                self.render();
            }
            Screen::Doc if !desktop => {
                self.close_overlay();
                if self.editor.is_some() {
                    self.screen = Screen::Editor;
                }
                self.render();
            }
            Screen::Doc => {
                self.close_overlay();
                self.render();
            }
            _ => {}
        }
        true
    }

    /// Notes the shown script's caret and scroll, before its DOM goes.
    pub(super) fn remember_view(&mut self) {
        if let Some(editor) = self.editor.as_ref() {
            if dom::by_id("ta").is_some() {
                self.views.insert(editor.referent, editor.view());
            }
        }
    }

    /// Puts the shown script away (its tab stays).
    fn park_editor(&mut self) {
        self.remember_view();
        if let Some(editor) = self.editor.as_mut() {
            if editor.find_open {
                editor.close_find();
            }
        }
        self.leave_editor();
    }

    /// Shows script `referent` in the middle, in its tab (opened if new).
    fn show_script(&mut self, referent: Ref) {
        if self.editor.as_ref().map(|editor| editor.referent) == Some(referent) {
            return;
        }
        let Some(text) = self.document.as_ref().and_then(|d| d.source(referent)) else {
            return;
        };
        self.park_editor();
        if !self.tabs.contains(&referent) {
            self.tabs.push(referent);
        }
        let history = self.histories.remove(&referent).unwrap_or_default();
        self.editor = Some(Editor::new(referent, text, history));
        self.draw_tabs();
        self.draw_center();
    }

    /// The middle follows the selection: its script, or the sad face.
    fn sync_center(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let selected = self
            .selected
            .and_then(|referent| document.dom().get(referent).map(|i| (referent, i)));
        match selected {
            Some((referent, instance)) if is_script_class(instance.class()) => {
                self.show_script(referent);
            }
            Some(_) => {
                if self.editor.is_some() {
                    self.park_editor();
                    self.draw_tabs();
                }
                self.draw_center();
            }
            None => {}
        }
    }

    /// Selects `referent` on the desktop layout: the row, Properties and
    /// the middle. Rows change in place, so a double-click still lands.
    pub(super) fn desk_select(&mut self, referent: Ref) {
        if self.selected != Some(referent) || self.props_ref != Some(referent) {
            self.selected = Some(referent);
            clear_class("sel");
            if let Some(row) = row_element(referent) {
                let _ = row.class_list().add_1("sel");
            }
            self.draw_props();
        }
        self.sync_center();
    }

    /// The desktop document screen's panes, after its frame is in place.
    pub(super) fn draw_desk_panes(&mut self) {
        for (side, key) in [(true, "pane-left"), (false, "pane-right")] {
            if let Some(width) = dom::storage_get(key).and_then(|w| w.parse::<f64>().ok()) {
                set_pane_width(side, width);
            }
        }
        self.props_ref = None;
        self.draw_props();
        self.draw_tabs();
        self.draw_center();
    }

    /// The Properties panel: the selected object's, or a hint.
    pub(super) fn draw_props(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let selected = self.selected.filter(|r| document.dom().get(*r).is_some());
        let keep = dom::html_by_id("props")
            .filter(|_| selected.is_some() && selected == self.props_ref)
            .map(|props| props.scroll_top());
        let html = match selected {
            Some(referent) => {
                let label = self
                    .clipboard
                    .as_ref()
                    .filter(|clipboard| !clipboard.is_empty())
                    .map(|clipboard| format!("«{}»", clipboard.label()));
                ui::props_panel(document, referent, label.as_deref())
            }
            None => desk_ui::props_empty(),
        };
        dom::set_html("props", &html);
        if let (Some(top), Some(props)) = (keep, dom::html_by_id("props")) {
            props.set_scroll_top(top);
        }
        self.props_ref = selected;
    }

    pub(super) fn draw_tabs(&mut self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let active = self.editor.as_ref().map(|editor| editor.referent);
        dom::set_html("tabs", &desk_ui::desk_tabs(document, &self.tabs, active));
        // Keep the shown tab in view.
        let strip = dom::html_by_id("tabs");
        let tab = strip.as_ref().and_then(|strip| {
            strip
                .query_selector(".dtab.on")
                .ok()
                .flatten()
                .and_then(|tab| tab.dyn_into::<HtmlElement>().ok())
        });
        if let (Some(strip), Some(tab)) = (strip, tab) {
            let left = tab.offset_left();
            let right = left + tab.offset_width();
            if left < strip.scroll_left() {
                strip.set_scroll_left(left);
            } else if right > strip.scroll_left() + strip.client_width() {
                strip.set_scroll_left(right - strip.client_width());
            }
        }
    }

    /// The middle: the shown script's editor, or why there is none.
    pub(super) fn draw_center(&mut self) {
        self.completion = None;
        let Some(document) = self.document.as_ref() else {
            return;
        };
        match self.editor.as_mut() {
            Some(editor) => {
                dom::set_html("center", &desk_ui::desk_editor());
                dom::set_html("tab-tools", &desk_ui::desk_tools());
                if editor.find_open {
                    editor.close_find();
                }
                let view = self
                    .views
                    .get(&editor.referent)
                    .copied()
                    .unwrap_or_default();
                editor.mount_view(self.font_size, view);
                self.update_editor_buttons();
                if self.complete_on {
                    dom::timeout(400, || {
                        let _ = Api::shared();
                    });
                }
                self.luau_attach();
            }
            None => {
                dom::set_html(
                    "center",
                    &desk_ui::desk_placeholder(document, self.selected),
                );
                dom::set_html("tab-tools", "");
                self.luau_attach();
            }
        }
        self.draw_caret_status();
    }

    /// A tab was clicked: show its script and select it in the tree.
    pub(super) fn open_tab(&mut self, referent: Ref) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        if document.dom().get(referent).is_none() {
            return;
        }
        let hidden = self.explorer.index_of(referent).is_none();
        let index = self.explorer.reveal(document.dom(), referent);
        if hidden {
            self.refresh_tree();
        }
        if let Some(index) = index {
            let visible = dom::html_by_id("tree").is_some_and(|tree| {
                let top = f64::from(tree.scroll_top());
                let y = index as f64 * row_height();
                y >= top && y <= top + f64::from(tree.client_height()) - row_height()
            });
            if !visible {
                self.scroll_tree_to(index);
            }
        }
        self.desk_select(referent);
        if let (Some(textarea), Some(code)) = (dom::textarea("ta"), dom::html_by_id("code")) {
            // Focus scrolls the (script-sized) textarea into view: undo that.
            let (top, left) = (code.scroll_top(), code.scroll_left());
            let _ = textarea.focus();
            code.set_scroll_top(top);
            code.set_scroll_left(left);
        }
    }

    /// Closes the tab of `referent` (its edits stay in the document).
    pub(super) fn close_tab(&mut self, referent: Ref) {
        let Some(position) = self.tabs.iter().position(|r| *r == referent) else {
            return;
        };
        let shown = self.editor.as_ref().map(|editor| editor.referent) == Some(referent);
        if shown {
            self.park_editor();
        }
        self.tabs.remove(position);
        self.views.remove(&referent);
        if shown {
            // The neighbour takes its place, as in any editor.
            if !self.tabs.is_empty() {
                let next = self.tabs[position.min(self.tabs.len() - 1)];
                self.open_tab(next);
                return;
            }
            self.draw_center();
        }
        self.draw_tabs();
    }

    /// Ctrl+PageDown / Ctrl+PageUp (and Ctrl+Tab in the app).
    pub(super) fn cycle_tab(&mut self, forward: bool) {
        if self.tabs.is_empty() {
            return;
        }
        let current = self
            .editor
            .as_ref()
            .and_then(|editor| self.tabs.iter().position(|r| *r == editor.referent));
        let count = self.tabs.len();
        let next = match current {
            Some(index) if forward => (index + 1) % count,
            Some(index) => (index + count - 1) % count,
            None => 0,
        };
        let referent = self.tabs[next];
        self.open_tab(referent);
    }

    /// After objects changed on the desktop layout: tabs whose scripts
    /// went close, a script changed under its editor reloads, and the
    /// panes redraw (the editor only when it has to).
    pub(super) fn desk_changed(&mut self, focus: Option<Ref>) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let dom_ = document.dom();
        self.tabs.retain(|referent| {
            dom_.get(*referent)
                .is_some_and(|instance| is_script_class(instance.class()))
        });
        let tabs = self.tabs.clone();
        self.views.retain(|referent, _| tabs.contains(referent));
        let shown = self.editor.as_ref().map(|editor| editor.referent);
        let stale = self.editor.as_ref().and_then(|editor| {
            document
                .source(editor.referent)
                .filter(|text| *text != editor.text)
        });
        let gone = self.selected.is_some_and(|r| dom_.get(r).is_none());
        let mut redraw = false;
        if let Some(referent) = shown {
            if !self.tabs.contains(&referent) {
                self.editor = None;
                self.histories.remove(&referent);
                redraw = true;
            } else if let Some(text) = stale {
                // Undo of an object edit put back another text.
                self.remember_view();
                self.editor = Some(Editor::new(referent, text, Default::default()));
                redraw = true;
            }
        }
        if gone {
            self.selected = None;
        }
        self.remember_scroll();
        self.refresh_tree();
        self.refresh_dirty();
        self.draw_scripts_seg();
        if redraw {
            self.draw_center();
        }
        self.props_ref = None;
        self.draw_props();
        if focus.is_some() {
            self.sync_center();
        } else if self.editor.is_none() {
            self.draw_center();
        }
        self.draw_tabs();
    }

    /// The script count (and edited badge) on the Scripts switch.
    pub(super) fn draw_scripts_seg(&self) {
        let Some(document) = self.document.as_ref() else {
            return;
        };
        if let Some(button) = dom::by_id("left-pane")
            .and_then(|pane| pane.query_selector("[data-act=tab-scripts]").ok().flatten())
        {
            let edited = document.edited_count();
            let badge = if edited > 0 {
                format!("<span class=\"badge\">{edited}</span>")
            } else {
                String::new()
            };
            button.set_inner_html(&format!(
                "{}{} <span class=\"cnt\">{}</span>{badge}",
                crate::icons::svg(crate::icons::symbols::CODE_BLOCKS, "i xs"),
                tr!("Скрипты", "Scripts"),
                crate::props::group_digits(self.scripts.len())
            ));
        }
    }

    /// Escape on the desktop layout: closes what is open, never the file.
    pub(super) fn desk_escape(&mut self, id: &str) -> bool {
        if self.renaming.is_some() {
            self.cancel_rename();
            return true;
        }
        if self.editor.as_ref().is_some_and(|editor| editor.find_open) && id != "q" {
            self.close_find();
            if let Some(textarea) = dom::textarea("ta") {
                let _ = textarea.focus();
            }
            return true;
        }
        if id == "q" {
            if let Some(input) = dom::input("q") {
                if !input.value().is_empty() {
                    input.set_value("");
                    self.on_input("q");
                }
                let _ = input.blur();
            }
            return true;
        }
        false
    }

    // ---- renaming in the tree -------------------------------------------

    /// Turns the name of `referent`'s row into a text field.
    pub(super) fn start_rename(&mut self, referent: Ref) {
        if self.renaming.is_some() {
            self.commit_rename();
        }
        let Some(document) = self.document.as_ref() else {
            return;
        };
        let Some(name) = document.dom().get(referent).map(|i| i.name().to_string()) else {
            return;
        };
        if row_element(referent).is_none() {
            if let Some(index) = self.explorer.reveal(document.dom(), referent) {
                self.refresh_tree();
                self.scroll_tree_to(index);
            }
        }
        let Some(label) =
            row_element(referent).and_then(|row| row.query_selector(".nm").ok().flatten())
        else {
            return;
        };
        if self.selected != Some(referent) {
            self.desk_select(referent);
        }
        label.set_inner_html(&desk_ui::rename_field(&name));
        self.renaming = Some(referent);
        if let Some(input) = dom::input("rn") {
            let _ = input.focus();
            input.select();
        }
    }

    /// Enter or leaving the field: rename to what was typed.
    pub(super) fn commit_rename(&mut self) {
        let Some(referent) = self.renaming.take() else {
            return;
        };
        let typed = dom::input("rn").map(|input| input.value());
        let Some(document) = self.document.as_mut() else {
            return;
        };
        let current = document
            .dom()
            .get(referent)
            .map(|i| i.name().to_string())
            .unwrap_or_default();
        let name = typed.unwrap_or_default().trim().to_string();
        if name.is_empty() || name == current {
            self.redraw_rows();
            return;
        }
        match document.rename(referent, &name) {
            Ok(true) => self.changed(Some(referent)),
            Ok(false) => self.redraw_rows(),
            Err(message) => {
                self.redraw_rows();
                self.snack(&message);
            }
        }
    }

    /// Escape: the row goes back to how it was.
    pub(super) fn cancel_rename(&mut self) {
        if self.renaming.take().is_some() {
            self.redraw_rows();
        }
    }

    fn redraw_rows(&mut self) {
        self.drawn_rows = (usize::MAX, 0);
        self.draw_tree();
    }

    /// A double-click in the tree: on the name, rename; elsewhere on a row
    /// with children, open or close it.
    pub(super) fn on_double_click(&mut self, target: &Element) {
        if target.closest(".tw, .rn").ok().flatten().is_some() {
            return;
        }
        let Some(row) = target.closest(".node[data-ref]").ok().flatten() else {
            return;
        };
        let Some(referent) = row
            .get_attribute("data-ref")
            .and_then(|value| value.parse::<u32>().ok())
            .map(Ref::new)
        else {
            return;
        };
        if target.closest(".n").ok().flatten().is_some() {
            self.start_rename(referent);
            return;
        }
        if let Some(document) = self.document.as_ref() {
            let has_children = document
                .dom()
                .get(referent)
                .is_some_and(|instance| !instance.children().is_empty());
            if has_children && !self.explorer.is_filtered() {
                self.explorer.toggle(document.dom(), referent);
                self.refresh_tree();
            }
        }
    }

    // ---- the mouse: dragging rows, resizing panes -------------------------

    pub(super) fn on_mouse_down(&mut self, event: &MouseEvent, target: &Element) {
        if !self.desktop || self.screen != Screen::Doc || event.button() != 0 {
            return;
        }
        if let Some(split) = target.closest(".split").ok().flatten() {
            let left = split.get_attribute("data-split").as_deref() == Some("left");
            let pane = dom::document()
                .query_selector(if left { ".left-pane" } else { ".right-pane" })
                .ok()
                .flatten();
            if let Some(pane) = pane {
                let width = pane.get_bounding_client_rect().width();
                self.gesture = Gesture::Resize(left, event.client_x(), width);
                let _ = dom::document()
                    .body()
                    .map(|body| body.class_list().add_1("resizing"));
                event.prevent_default();
            }
            return;
        }
        if target
            .closest("input, button, .tw")
            .ok()
            .flatten()
            .is_some()
        {
            return;
        }
        if let Some(row) = target.closest(".node[data-ref]").ok().flatten() {
            if let Some(referent) = row
                .get_attribute("data-ref")
                .and_then(|value| value.parse::<u32>().ok())
            {
                self.gesture =
                    Gesture::Press(Ref::new(referent), event.client_x(), event.client_y());
            }
        }
    }

    pub(super) fn on_mouse_move(&mut self, event: &MouseEvent) {
        let (x, y) = (event.client_x(), event.client_y());
        match self.gesture {
            Gesture::None => {}
            Gesture::Press(referent, start_x, start_y) => {
                if event.buttons() & 1 == 0 {
                    self.gesture = Gesture::None;
                    return;
                }
                if (x - start_x).abs() + (y - start_y).abs() >= DRAG_SLOP {
                    self.begin_drag(referent);
                    self.drag_to(x, y);
                }
            }
            Gesture::Drag(_) => {
                if event.buttons() & 1 == 0 {
                    self.end_gesture();
                    return;
                }
                self.drag_to(x, y);
            }
            Gesture::Resize(left, start, width) => {
                let delta = f64::from(x - start);
                let width = if left { width + delta } else { width - delta };
                set_pane_width(left, width);
            }
        }
    }

    pub(super) fn on_mouse_up(&mut self, event: &MouseEvent) {
        match self.gesture {
            Gesture::Drag(dragging) => {
                let target = row_at(event.client_x(), event.client_y()).map(|(_, r)| r);
                self.end_gesture();
                // The click that follows the release is not a selection.
                self.just_dragged = true;
                dom::timeout(0, || {
                    super::with_app(|app| app.just_dragged = false);
                });
                if let Some(target) = target.filter(|target| *target != dragging) {
                    self.move_into(dragging, Some(target));
                }
            }
            Gesture::Resize(left, _, _) => {
                let width = dom::document()
                    .query_selector(if left { ".left-pane" } else { ".right-pane" })
                    .ok()
                    .flatten()
                    .map(|pane| pane.get_bounding_client_rect().width());
                if let Some(width) = width {
                    dom::storage_set(
                        if left { "pane-left" } else { "pane-right" },
                        &width.round().to_string(),
                    );
                }
                self.end_gesture();
                // The editor's lines in view depend on its width.
                if let Some(editor) = self.editor.as_mut() {
                    editor.view_moved();
                    editor.draw(true);
                }
            }
            _ => self.gesture = Gesture::None,
        }
    }

    fn begin_drag(&mut self, referent: Ref) {
        if self.renaming.is_some() {
            self.commit_rename();
        }
        let Some(document) = self.document.as_ref() else {
            self.gesture = Gesture::None;
            return;
        };
        let Some(instance) = document.dom().get(referent) else {
            self.gesture = Gesture::None;
            return;
        };
        self.gesture = Gesture::Drag(referent);
        self.drag_ref = Some(referent);
        if let Some(row) = row_element(referent) {
            let _ = row.class_list().add_1("dragging");
        }
        let (glyph, family) = crate::icons::class_icon(instance.class());
        let html = format!(
            "<span class=\"ic {}\">{}</span><span>{}</span>",
            family.css(),
            crate::icons::svg(glyph, "i xs"),
            ui::esc(instance.name())
        );
        let document = dom::document();
        if let (Ok(ghost), Some(body)) = (document.create_element("div"), document.body()) {
            ghost.set_id("drag-ghost");
            ghost.set_class_name("drag-ghost");
            ghost.set_inner_html(&html);
            let _ = body.append_child(&ghost);
            let _ = body.class_list().add_1("dragging-row");
        }
    }

    /// The pointer moved while dragging: the ghost follows, the row under
    /// it lights up, and the tree scrolls near its edges.
    fn drag_to(&mut self, x: i32, y: i32) {
        let Gesture::Drag(dragging) = self.gesture else {
            return;
        };
        dom::set_style_id(
            "drag-ghost",
            "transform",
            &format!("translate({}px,{}px)", x + 14, y + 10),
        );
        clear_class("drop-into");
        let mut allowed = false;
        if let Some((row, target)) = row_at(x, y) {
            if target != dragging {
                let _ = row.class_list().add_1("drop-into");
                allowed = true;
            }
        }
        dom::toggle_class("drag-ghost", "no", !allowed);
        if let Some(tree) = dom::html_by_id("tree") {
            let rect = tree.get_bounding_client_rect();
            let y = f64::from(y);
            let edge = 28.0;
            let step = if y < rect.top() + edge && y > rect.top() - edge {
                -14
            } else if y > rect.bottom() - edge && y < rect.bottom() + edge {
                14
            } else {
                0
            };
            if step != 0 {
                tree.set_scroll_top(tree.scroll_top() + step);
                self.draw_tree();
                if let Some(row) = row_element(dragging) {
                    let _ = row.class_list().add_1("dragging");
                }
            }
        }
    }

    pub(super) fn end_gesture(&mut self) {
        self.gesture = Gesture::None;
        self.drag_ref = None;
        if let Some(ghost) = dom::by_id("drag-ghost") {
            ghost.remove();
        }
        clear_class("drop-into");
        clear_class("dragging");
        if let Some(body) = dom::document().body() {
            let _ = body.class_list().remove_2("dragging-row", "resizing");
        }
    }

    // ---- suggestions at the caret ------------------------------------------

    /// Puts the suggestion list under the word being typed (or over it,
    /// when there is no room below), its labels lined up with the word.
    pub(super) fn place_popup(&self) {
        let (Some(editor), Some((completion, _, _))) =
            (self.editor.as_ref(), self.completion.as_ref())
        else {
            return;
        };
        let (Some(popup), Some(code)) = (dom::html_by_id("suggest"), dom::html_by_id("code"))
        else {
            return;
        };
        let (x, y, line_height) = editor.point_of(completion.start);
        let gutter = dom::html_by_id("gutter").map_or(44.0, |g| f64::from(g.offset_width()));
        let (top, height) = (
            f64::from(code.scroll_top()),
            f64::from(code.client_height()),
        );
        let (left, width) = (
            f64::from(code.scroll_left()),
            f64::from(code.client_width()),
        );
        let (popup_width, popup_height) = (
            f64::from(popup.offset_width()),
            f64::from(popup.offset_height()),
        );
        let below = y + line_height + 2.0;
        let py = if below + popup_height > top + height && y - popup_height - 2.0 >= top {
            y - popup_height - 2.0
        } else {
            below
        };
        // The icon's width left of the label: the labels start where the
        // word does.
        let px = (x - 33.0)
            .min(left + width - gutter - popup_width - 6.0)
            .max(left.max(0.0) + 2.0);
        dom::set_style(&popup, "left", &format!("{px}px"));
        dom::set_style(&popup, "top", &format!("{py}px"));
    }

    /// Keeps the chosen suggestion in view inside the list.
    pub(super) fn scroll_popup(&self) {
        let Some(popup) = dom::html_by_id("suggest") else {
            return;
        };
        let Some(item) = popup
            .query_selector(".sg.on")
            .ok()
            .flatten()
            .and_then(|item| item.dyn_into::<HtmlElement>().ok())
        else {
            return;
        };
        let (top, bottom) = (item.offset_top(), item.offset_top() + item.offset_height());
        if top < popup.scroll_top() {
            popup.set_scroll_top(top - 4);
        } else if bottom > popup.scroll_top() + popup.client_height() {
            popup.set_scroll_top(bottom - popup.client_height() + 4);
        }
    }
}

/// Sets a side pane's width (kept within reason for the window).
fn set_pane_width(left: bool, width: f64) {
    let window_width = dom::window()
        .inner_width()
        .ok()
        .and_then(|w| w.as_f64())
        .unwrap_or(1200.0);
    let width = width.clamp(200.0, (window_width * 0.4).max(220.0));
    dom::set_style_id(
        "desk",
        if left { "--left-w" } else { "--right-w" },
        &format!("{}px", width.round()),
    );
}
