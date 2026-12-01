//! The square colour picker (instead of the system's, which on Android is
//! a short grid of presets): drag on the saturation × brightness square
//! and the hue bar, or type a hex code. It edits a hidden `<input>` (the
//! accent, an editor colour, a Color3 field) live, as the system picker
//! did, and puts things back on "Cancel".

use wasm_bindgen::JsCast;
use web_sys::{Element, HtmlElement, MouseEvent};

use super::{dom, App};
use crate::settings::{self, Look, Rgb};

/// What is being dragged.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Drag {
    Square,
    Hue,
}

pub(super) struct Picker {
    /// The hidden input it edits (`set-accent`, `set-syn-kw`, `pc`).
    target: String,
    hue: f64,
    saturation: f64,
    value: f64,
    /// The colour it opened on.
    original: Rgb,
    /// The settings as they were, for "Cancel" on the settings screen.
    look: Option<Look>,
    drag: Option<Drag>,
}

impl Picker {
    fn rgb(&self) -> Rgb {
        settings::hsv_to_rgb(self.hue, self.saturation, self.value)
    }
}

fn host() -> Option<Element> {
    if let Some(found) = dom::by_id("picker") {
        return Some(found);
    }
    let document = dom::document();
    let element = document.create_element("div").ok()?;
    element.set_id("picker");
    document.body()?.append_child(&element).ok()?;
    Some(element)
}

impl App {
    /// Opens the picker on hidden input `target`.
    pub(super) fn open_picker(&mut self, target: &str) {
        // A Color3 starts from its R, G, B fields: they may have been typed.
        let typed = (target == "pc")
            .then(|| {
                let mut rgb = [0u8; 3];
                for (index, channel) in rgb.iter_mut().enumerate() {
                    *channel = dom::input(&format!("pf{index}"))?
                        .value()
                        .trim()
                        .parse()
                        .ok()?;
                }
                Some(rgb)
            })
            .flatten();
        let start = typed
            .or_else(|| dom::input(target).and_then(|input| settings::parse_hex(&input.value())))
            .unwrap_or([0x33, 0x5f, 0xff]);
        let title = match target {
            "set-accent" => tr!("Свой цвет интерфейса", "Custom interface colour"),
            "pc" => tr!("Цвет", "Colour"),
            _ => tr!("Цвет в редакторе", "Editor colour"),
        };
        let Some(host) = host() else {
            return;
        };
        host.set_inner_html(&settings::color_picker(title, start));
        let (hue, saturation, value) = settings::rgb_to_hsv(start);
        self.picker = Some(Picker {
            target: target.to_string(),
            hue,
            saturation,
            value,
            original: start,
            look: target.starts_with("set-").then(|| self.look.clone()),
            drag: None,
        });
        self.draw_picker(true);
    }

    pub(super) fn picker_open(&self) -> bool {
        self.picker.is_some()
    }

    /// Moves the dot, the knob and the preview to the picker's colour.
    fn draw_picker(&self, with_hex: bool) {
        let Some(picker) = self.picker.as_ref() else {
            return;
        };
        let colour = settings::hex(picker.rgb());
        dom::set_style_id(
            "cp-sv",
            "--hue",
            &format!("hsl({:.1}deg 100% 50%)", picker.hue),
        );
        dom::set_style_id(
            "cp-dot",
            "left",
            &format!("{:.2}%", picker.saturation * 100.0),
        );
        dom::set_style_id(
            "cp-dot",
            "top",
            &format!("{:.2}%", (1.0 - picker.value) * 100.0),
        );
        dom::set_style_id("cp-dot", "--sw", &colour);
        dom::set_style_id(
            "cp-knob",
            "left",
            &format!("{:.2}%", picker.hue / 360.0 * 100.0),
        );
        dom::set_style_id("cp-new", "--sw", &colour);
        if with_hex {
            if let Some(input) = dom::input("cp-hex") {
                input.set_value(&colour);
            }
        }
    }

    /// Writes the picker's colour into its input and lets the page react,
    /// as the system picker's `input` event did.
    fn apply_picker(&mut self) {
        let Some(picker) = self.picker.as_ref() else {
            return;
        };
        let colour = settings::hex(picker.rgb());
        let target = picker.target.clone();
        self.set_picked(&target, &colour);
    }

    fn set_picked(&mut self, target: &str, colour: &str) {
        let Some(input) = dom::input(target) else {
            return;
        };
        input.set_value(colour);
        // The swatch beside the input shows it too.
        if let Some(parent) = input.parent_element() {
            if let Ok(Some(swatch)) = parent.query_selector(".tok-sw") {
                if let Some(swatch) = swatch.dyn_ref::<HtmlElement>() {
                    let _ = swatch.style().set_property("--sw", colour);
                }
            } else if let Some(parent) = parent.dyn_ref::<HtmlElement>() {
                let _ = parent.style().set_property("--sw", colour);
            }
        }
        if target == "pc" {
            self.color_picked();
        } else {
            self.settings_input(target);
        }
    }

    /// A press on the square or the hue bar starts a drag there.
    pub(super) fn picker_pointer_down(&mut self, event: &MouseEvent) -> bool {
        if self.picker.is_none() {
            return false;
        }
        let drag = match super::target_id(event).as_str() {
            "cp-sv" | "cp-dot" => Drag::Square,
            "cp-hue" | "cp-knob" => Drag::Hue,
            _ => return false,
        };
        event.prevent_default();
        if let Some(picker) = self.picker.as_mut() {
            picker.drag = Some(drag);
        }
        self.picker_drag_to(event);
        true
    }

    /// The pointer moved: follow it if dragging.
    pub(super) fn picker_pointer_move(&mut self, event: &MouseEvent) -> bool {
        if self.picker.as_ref().and_then(|p| p.drag).is_none() {
            return false;
        }
        event.prevent_default();
        self.picker_drag_to(event);
        true
    }

    pub(super) fn picker_pointer_up(&mut self) {
        if let Some(picker) = self.picker.as_mut() {
            picker.drag = None;
        }
    }

    fn picker_drag_to(&mut self, event: &MouseEvent) {
        let Some(drag) = self.picker.as_ref().and_then(|p| p.drag) else {
            return;
        };
        let id = match drag {
            Drag::Square => "cp-sv",
            Drag::Hue => "cp-hue",
        };
        let Some(area) = dom::by_id(id) else {
            return;
        };
        let rect = area.get_bounding_client_rect();
        let fraction = |at: i32, start: f64, size: f64| {
            if size <= 0.0 {
                0.0
            } else {
                ((f64::from(at) - start) / size).clamp(0.0, 1.0)
            }
        };
        let x = fraction(event.client_x(), rect.left(), rect.width());
        let y = fraction(event.client_y(), rect.top(), rect.height());
        if let Some(picker) = self.picker.as_mut() {
            match drag {
                Drag::Square => {
                    picker.saturation = x;
                    picker.value = 1.0 - y;
                }
                // 359.9: the far end of the bar is red again, not hue 0's twin.
                Drag::Hue => picker.hue = (x * 360.0).min(359.9),
            }
        }
        self.draw_picker(true);
        self.apply_picker();
    }

    /// The hex field changed.
    pub(super) fn picker_hex(&mut self) {
        let Some(rgb) =
            dom::input("cp-hex").and_then(|input| settings::parse_hex(input.value().trim()))
        else {
            return;
        };
        self.picker_set(rgb, false);
    }

    /// A quick colour (or "as it was") was tapped.
    pub(super) fn picker_set(&mut self, rgb: Rgb, with_hex: bool) {
        let Some(picker) = self.picker.as_mut() else {
            return;
        };
        let (hue, saturation, value) = settings::rgb_to_hsv(rgb);
        // A grey has no hue of its own: keep the bar where it is.
        if saturation > 0.0 && value > 0.0 {
            picker.hue = hue;
        }
        picker.saturation = saturation;
        picker.value = value;
        self.draw_picker(with_hex);
        self.apply_picker();
    }

    /// "Done".
    pub(super) fn picker_ok(&mut self) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        if let Some(host) = dom::by_id("picker") {
            host.set_inner_html("");
        }
        if picker.target.starts_with("set-") {
            // Check marks and swatches follow the new colour.
            self.render();
        }
    }

    /// "Cancel", the scrim, Escape, Back: everything as it was.
    pub(super) fn picker_cancel(&mut self) {
        let Some(picker) = self.picker.take() else {
            return;
        };
        if let Some(host) = dom::by_id("picker") {
            host.set_inner_html("");
        }
        match picker.look {
            Some(look) => {
                self.look = look;
                self.save_look();
                self.render();
            }
            None => {
                let colour = settings::hex(picker.original);
                self.set_picked(&picker.target, &colour);
            }
        }
    }
}
