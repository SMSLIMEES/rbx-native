//! The look of the app: interface colour, editor colours and the settings
//! screen that changes them.
//!
//! A [`Look`] is stored as one short line (`accent=#335fff;syn=studio;
//! kw=#ff0000`) and turned into CSS that overrides `style.css`'s colour
//! variables: [`Look::css`]. The page puts that CSS in before its first
//! paint, so a custom theme never flashes the default one.

use std::fmt::Write;

use crate::icons::icon;
use crate::icons::symbols as s;
use crate::ui::{esc, icon_btn};

/// An sRGB colour.
pub type Rgb = [u8; 3];

/// The syntax colour variables, their short storage keys and names.
pub const TOKENS: [(&str, &str, &str, &str); 11] = [
    ("syn-keyword", "kw", "Ключевые слова", "Keywords"),
    ("syn-string", "str", "Строки", "Strings"),
    ("syn-number", "num", "Числа", "Numbers"),
    ("syn-comment", "com", "Комментарии", "Comments"),
    ("syn-builtin", "bi", "Встроенные", "Built-ins"),
    ("syn-function", "fn", "Функции", "Functions"),
    (
        "syn-constant",
        "const",
        "true, false, nil",
        "true, false, nil",
    ),
    ("syn-self", "self", "self", "self"),
    ("syn-operator", "op", "Операторы", "Operators"),
    ("syn-text", "text", "Текст", "Text"),
    ("code-bg", "bg", "Фон редактора", "Editor background"),
];

/// The program's style: the whole interface's shapes, density and
/// colours. Stored on its own (`style`), so the page can put it on
/// `<html data-style>` before its first paint.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Style {
    /// Material 3 (Material You), the phone app's own.
    Material,
    /// Microsoft Fluent, as Windows 11 apps look.
    Fluent,
    /// Roblox Studio's panels and script editor.
    Studio,
    /// A dark code editor: activity bar, problems and output panel,
    /// status bar.
    Ide,
}

impl Style {
    pub const ALL: [Style; 4] = [Style::Material, Style::Fluent, Style::Studio, Style::Ide];

    pub fn key(self) -> &'static str {
        match self {
            Style::Material => "material",
            Style::Fluent => "fluent",
            Style::Studio => "studio",
            Style::Ide => "ide",
        }
    }

    pub fn from_key(key: &str) -> Style {
        Style::ALL
            .into_iter()
            .find(|style| style.key() == key)
            .unwrap_or(Style::Material)
    }

    pub fn label(self) -> &'static str {
        match self {
            Style::Material => "Material You",
            Style::Fluent => "Fluent",
            Style::Studio => "Roblox Studio",
            Style::Ide => tr!("Редактор кода", "Code editor"),
        }
    }

    pub fn description(self) -> &'static str {
        match self {
            Style::Material => tr!(
                "Скруглённый Material 3 от Google, цвет на выбор",
                "Google's rounded Material 3, in a colour you pick"
            ),
            Style::Fluent => tr!(
                "Как приложения Windows 11 от Microsoft",
                "Like Microsoft's Windows 11 apps"
            ),
            Style::Studio => tr!(
                "Панели и редактор скриптов Roblox Studio",
                "Roblox Studio's panels and script editor"
            ),
            Style::Ide => tr!(
                "Тёмная IDE: панель действий, проблемы, строка состояния",
                "A dark IDE: activity bar, problems, status bar"
            ),
        }
    }

    /// Whether the interface colour builds the whole palette (surfaces
    /// too). The other styles keep their surfaces and take it as their
    /// accent: buttons, selection, switches.
    pub fn takes_palette(self) -> bool {
        self == Style::Material
    }

    /// The style's own accent, what "no colour picked" looks like.
    /// The editor colours `style.css` gives this style, in [`TOKENS`]'
    /// order; `None` for Material, whose come from the interface colour.
    fn syntax_colours(self, dark: bool) -> Option<[&'static str; 11]> {
        Some(match (self, dark) {
            (Style::Material, _) => return None,
            (Style::Fluent, false) => [
                "#0000ff", "#a31515", "#098658", "#008000", "#267f99", "#795e26", "#0070c1",
                "#0000ff", "#3b3b3b", "#1f1f1f", "#ffffff",
            ],
            (Style::Fluent, true) => [
                "#569cd6", "#ce9178", "#b5cea8", "#6a9955", "#4ec9b0", "#dcdcaa", "#4fc1ff",
                "#569cd6", "#d4d4d4", "#d4d4d4", "#1e1e1e",
            ],
            (Style::Studio, false) => [
                "#00007f", "#7f007f", "#007f7f", "#007f09", "#00007f", "#000000", "#007f7f",
                "#00007f", "#7f7f00", "#000000", "#ffffff",
            ],
            (Style::Studio, true) => [
                "#f86d7c", "#adf195", "#ffc600", "#666666", "#84d6f7", "#fdfbac", "#ffc600",
                "#f86d7c", "#cccccc", "#cccccc", "#252525",
            ],
            (Style::Ide, false) => [
                "#cf222e", "#0a3069", "#953800", "#59636e", "#0550ae", "#6639ba", "#0550ae",
                "#953800", "#1f2328", "#1f2328", "#ffffff",
            ],
            (Style::Ide, true) => [
                "#ff7b72", "#7ee787", "#ffa657", "#8b949e", "#79c0ff", "#d2a8ff", "#79c0ff",
                "#ffa657", "#ff7b72", "#e6edf3", "#0d1117",
            ],
        })
    }

    pub fn default_accent(self, dark: bool) -> &'static str {
        match (self, dark) {
            (Style::Material, false) => "#3b6939",
            (Style::Material, true) => "#a1d39a",
            (Style::Fluent, false) => "#005fb8",
            (Style::Fluent, true) => "#60cdff",
            (Style::Studio, false) => "#0079d3",
            (Style::Studio, true) => "#00a2ff",
            (Style::Ide, false) => "#1a7f37",
            (Style::Ide, true) => "#3fb950",
        }
    }
}

/// Ready-made editor colour sets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Syntax {
    /// `style.css`'s colours, from the interface palette.
    Theme,
    /// Roblox Studio's default script editor colours.
    Studio,
    Monokai,
    GitHub,
}

impl Syntax {
    pub const ALL: [Syntax; 4] = [
        Syntax::Theme,
        Syntax::Studio,
        Syntax::Monokai,
        Syntax::GitHub,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Syntax::Theme => "theme",
            Syntax::Studio => "studio",
            Syntax::Monokai => "monokai",
            Syntax::GitHub => "github",
        }
    }

    pub fn from_key(key: &str) -> Option<Syntax> {
        Syntax::ALL.into_iter().find(|syntax| syntax.key() == key)
    }

    pub fn label(self) -> &'static str {
        match self {
            Syntax::Theme => tr!("Как интерфейс", "Like the interface"),
            Syntax::Studio => "Roblox Studio",
            Syntax::Monokai => "Monokai",
            Syntax::GitHub => "GitHub",
        }
    }

    /// The colours for a light and a dark page, in [`TOKENS`] order;
    /// `None` keeps `style.css`.
    fn colours(self, dark: bool) -> Option<[&'static str; 11]> {
        Some(match (self, dark) {
            (Syntax::Theme, _) => return None,
            (Syntax::Studio, false) => [
                "#0000ff", "#7f007f", "#007f7f", "#007f00", "#0000ff", "#000000", "#007f7f",
                "#0000ff", "#7f7f00", "#000000", "#ffffff",
            ],
            (Syntax::Studio, true) => [
                "#f86d7c", "#adf195", "#ffc600", "#666666", "#84d6f7", "#fdfbac", "#ffc600",
                "#f86d7c", "#cccccc", "#cccccc", "#252525",
            ],
            (Syntax::Monokai, _) => [
                "#f92672", "#e6db74", "#ae81ff", "#75715e", "#66d9ef", "#a6e22e", "#ae81ff",
                "#fd971f", "#f92672", "#f8f8f2", "#272822",
            ],
            (Syntax::GitHub, false) => [
                "#cf222e", "#0a3069", "#0550ae", "#6e7781", "#8250df", "#8250df", "#0550ae",
                "#953800", "#cf222e", "#24292f", "#ffffff",
            ],
            (Syntax::GitHub, true) => [
                "#ff7b72", "#a5d6ff", "#79c0ff", "#8b949e", "#d2a8ff", "#d2a8ff", "#79c0ff",
                "#ffa657", "#ff7b72", "#c9d1d9", "#0d1117",
            ],
        })
    }
}

/// Interface colours offered as swatches (the first is `style.css`'s).
pub const ACCENTS: [(&str, &str, &str); 8] = [
    ("#3b6939", "Шалфей", "Sage"),
    ("#335fff", "Roblox", "Roblox"),
    ("#1063c5", "Океан", "Ocean"),
    ("#6750a4", "Фиалка", "Violet"),
    ("#b3261e", "Рубин", "Ruby"),
    ("#c26a00", "Янтарь", "Amber"),
    ("#00696e", "Бирюза", "Teal"),
    ("#984061", "Роза", "Rose"),
];

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Look {
    /// The interface's seed colour; `None` is the default sage green.
    pub accent: Option<Rgb>,
    pub syntax: Syntax,
    /// Single editor colours set by hand, by [`TOKENS`] key; they win over
    /// the preset in light and dark alike.
    pub overrides: Vec<(&'static str, Rgb)>,
}

impl Default for Look {
    fn default() -> Look {
        Look {
            accent: None,
            syntax: Syntax::Theme,
            overrides: Vec::new(),
        }
    }
}

pub fn parse_hex(text: &str) -> Option<Rgb> {
    let hex = text.trim().strip_prefix('#').unwrap_or(text.trim());
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let channel = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some([channel(0)?, channel(2)?, channel(4)?])
}

pub fn hex(rgb: Rgb) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

impl Look {
    /// Reads a stored look; anything unknown is skipped.
    pub fn parse(text: &str) -> Look {
        let mut look = Look::default();
        for part in text.split(';') {
            let Some((key, value)) = part.split_once('=') else {
                continue;
            };
            match key.trim() {
                "accent" => look.accent = parse_hex(value),
                "syn" => look.syntax = Syntax::from_key(value.trim()).unwrap_or(Syntax::Theme),
                other => {
                    if let (Some(token), Some(rgb)) = (token_key(other), parse_hex(value)) {
                        look.set_override(token, Some(rgb));
                    }
                }
            }
        }
        look
    }

    /// The stored form, empty for the default look.
    pub fn serialize(&self) -> String {
        let mut parts = Vec::new();
        if let Some(accent) = self.accent {
            parts.push(format!("accent={}", hex(accent)));
        }
        if self.syntax != Syntax::Theme {
            parts.push(format!("syn={}", self.syntax.key()));
        }
        for (key, rgb) in &self.overrides {
            parts.push(format!("{key}={}", hex(*rgb)));
        }
        parts.join(";")
    }

    pub fn is_default(&self) -> bool {
        *self == Look::default()
    }

    pub fn set_override(&mut self, key: &'static str, rgb: Option<Rgb>) {
        self.overrides.retain(|(k, _)| *k != key);
        if let Some(rgb) = rgb {
            self.overrides.push((key, rgb));
        }
    }

    /// The colour token `key` shows on a light or dark page.
    pub fn token_colour(&self, key: &str, dark: bool) -> String {
        self.token_colour_in(key, dark, Style::Material)
    }

    /// [`Look::token_colour`] as seen under `style`, whose own editor
    /// colours stand when the syntax follows the theme.
    pub fn token_colour_in(&self, key: &str, dark: bool, style: Style) -> String {
        if let Some((_, rgb)) = self.overrides.iter().find(|(k, _)| *k == key) {
            return hex(*rgb);
        }
        let index = TOKENS.iter().position(|t| t.1 == key).unwrap_or(0);
        if let Some(colours) = self.syntax.colours(dark).or(style.syntax_colours(dark)) {
            return colours[index].to_string();
        }
        let palette = self.accent.map(|seed| Palette::new(seed, dark));
        default_token(index, dark, palette.as_ref())
    }

    /// CSS overriding `style.css`'s colours; empty for the default look.
    pub fn css(&self) -> String {
        self.css_for(Style::Material)
    }

    /// [`Look::css`] under `style`: Material makes its whole palette from
    /// the interface colour, the other styles take it as their accent; the
    /// editor colours apply to every style. The selectors outweigh the
    /// styles' own (`:root[data-style=…]`).
    pub fn css_for(&self, style: Style) -> String {
        let accent = self.accent;
        if self.syntax == Syntax::Theme && self.overrides.is_empty() && accent.is_none() {
            return String::new();
        }
        let mut out = String::new();
        for dark in [false, true] {
            out.push_str(if dark {
                ":root:root:root[data-theme=\"dark\"]{"
            } else {
                ":root:root:root{"
            });
            if let (Some(seed), false) = (accent, style.takes_palette()) {
                let palette = Palette::new(seed, dark);
                let roles = palette.roles();
                for (name, value) in &roles {
                    if matches!(
                        *name,
                        "primary"
                            | "on-primary"
                            | "primary-container"
                            | "on-primary-container"
                            | "inverse-primary"
                    ) {
                        let _ = write!(out, "--{name}:{value};");
                    }
                }
                // Studio's status bar is the accent with white text, in
                // both themes: the light theme's tone keeps that readable.
                if style == Style::Studio {
                    let strong = hex(Palette::new(seed, false).primary());
                    let _ = write!(out, "--status-bg:{strong};");
                }
            }
            if let (Some(seed), true) = (accent, style.takes_palette()) {
                let palette = Palette::new(seed, dark);
                for (name, value) in palette.roles() {
                    let _ = write!(out, "--{name}:{value};");
                }
                if self.syntax == Syntax::Theme {
                    for (index, (var, ..)) in TOKENS.iter().enumerate().take(10) {
                        let _ = write!(
                            out,
                            "--{var}:{};",
                            default_token(index, dark, Some(&palette))
                        );
                    }
                }
                let _ = write!(out, "--code-line:{};", rgba(palette.primary(), 0.07));
            }
            let custom_code =
                self.syntax != Syntax::Theme || self.overrides.iter().any(|o| o.0 == "bg");
            for (var, key, ..) in TOKENS {
                let touched =
                    self.syntax != Syntax::Theme || self.overrides.iter().any(|o| o.0 == key);
                if touched {
                    let _ = write!(out, "--{var}:{};", self.token_colour(key, dark));
                }
            }
            if custom_code {
                let bg = parse_hex(&self.token_colour("bg", dark)).unwrap_or([255; 3]);
                let darkish = luminance(bg) < 0.4;
                let gutter = mix(bg, if darkish { [255; 3] } else { [0; 3] }, 0.04);
                let _ = write!(
                    out,
                    "--code-gutter:{};--code-line:{};",
                    hex(gutter),
                    if darkish {
                        "rgba(255,255,255,.06)"
                    } else {
                        "rgba(0,0,0,.05)"
                    }
                );
            }
            out.push('}');
        }
        out
    }
}

fn token_key(key: &str) -> Option<&'static str> {
    TOKENS.iter().find(|t| t.1 == key).map(|t| t.1)
}

/// `style.css`'s token colours, or the ones a custom palette derives.
fn default_token(index: usize, dark: bool, palette: Option<&Palette>) -> String {
    const LIGHT: [&str; 11] = [
        "#3b6939", "#2f6a6f", "#8a5300", "#6f786c", "#4e5f8a", "#2c5f87", "#8a5300", "#7a4e8a",
        "#50584d", "#1f241e", "#ffffff",
    ];
    const DARK: [&str; 11] = [
        "#a1d39a", "#9fd0c9", "#e9c08e", "#8a9286", "#b4c4ef", "#9ccbea", "#e9c08e", "#dbb8e8",
        "#b5bdb0", "#dde3d8", "#0b0f0a",
    ];
    if let Some(palette) = palette {
        let tone = if dark { 80.0 } else { 40.0 };
        let hue = palette.hue;
        let pick = |offset: f64, chroma: f64| hex(lch_to_rgb(tone, chroma, hue + offset));
        return match index {
            0 => hex(palette.primary()),
            1 => pick(-120.0, 30.0),
            2 | 6 => pick(150.0, 40.0),
            3 => hex(lch_to_rgb(if dark { 60.0 } else { 50.0 }, 6.0, hue)),
            4 => pick(90.0, 30.0),
            5 => pick(60.0, 34.0),
            7 => pick(-60.0, 30.0),
            8 => hex(lch_to_rgb(if dark { 75.0 } else { 35.0 }, 8.0, hue)),
            9 => hex(lch_to_rgb(if dark { 90.0 } else { 12.0 }, 4.0, hue)),
            _ => hex(lch_to_rgb(if dark { 4.0 } else { 100.0 }, 0.0, hue)),
        };
    }
    (if dark { DARK } else { LIGHT })[index].to_string()
}

/// A Material 3 "tonal spot" scheme from one seed colour, with CIELAB
/// lightness standing in for HCT tone.
pub struct Palette {
    hue: f64,
    chroma: f64,
    dark: bool,
}

impl Palette {
    pub fn new(seed: Rgb, dark: bool) -> Palette {
        let (_, chroma, hue) = rgb_to_lch(seed);
        Palette {
            hue,
            chroma: chroma.clamp(36.0, 64.0),
            dark,
        }
    }

    fn tone(&self, chroma: f64, hue_shift: f64, light: f64, dark: f64) -> Rgb {
        lch_to_rgb(
            if self.dark { dark } else { light },
            chroma,
            self.hue + hue_shift,
        )
    }

    fn primary(&self) -> Rgb {
        self.tone(self.chroma, 0.0, 40.0, 80.0)
    }

    /// Every colour role `style.css` defines, as CSS values.
    pub fn roles(&self) -> Vec<(&'static str, String)> {
        let c = self.chroma;
        let p = |light: f64, dark: f64| hex(self.tone(c, 0.0, light, dark));
        let sec = |light: f64, dark: f64| hex(self.tone(16.0, 0.0, light, dark));
        let ter = |light: f64, dark: f64| hex(self.tone(24.0, 60.0, light, dark));
        let n = |light: f64, dark: f64| hex(self.tone(5.0, 0.0, light, dark));
        let nv = |light: f64, dark: f64| hex(self.tone(9.0, 0.0, light, dark));
        vec![
            ("primary", p(40.0, 80.0)),
            ("on-primary", p(100.0, 20.0)),
            ("primary-container", p(90.0, 30.0)),
            ("on-primary-container", p(10.0, 90.0)),
            ("secondary", sec(40.0, 80.0)),
            ("on-secondary", sec(100.0, 20.0)),
            ("secondary-container", sec(90.0, 30.0)),
            ("on-secondary-container", sec(10.0, 90.0)),
            ("tertiary", ter(40.0, 80.0)),
            ("on-tertiary", ter(100.0, 20.0)),
            ("tertiary-container", ter(90.0, 30.0)),
            ("on-tertiary-container", ter(10.0, 90.0)),
            ("surface", n(98.0, 6.0)),
            ("surface-dim", n(87.0, 6.0)),
            ("surface-bright", n(98.0, 24.0)),
            ("surface-container-lowest", n(100.0, 4.0)),
            ("surface-container-low", n(96.0, 10.0)),
            ("surface-container", n(94.0, 12.0)),
            ("surface-container-high", n(92.0, 17.0)),
            ("surface-container-highest", n(90.0, 22.0)),
            ("on-surface", n(10.0, 90.0)),
            ("on-surface-variant", nv(30.0, 80.0)),
            ("outline", nv(50.0, 60.0)),
            ("outline-variant", nv(80.0, 30.0)),
            ("inverse-surface", n(20.0, 90.0)),
            ("inverse-on-surface", n(95.0, 20.0)),
            ("inverse-primary", p(80.0, 40.0)),
        ]
    }
}

fn rgba(rgb: Rgb, alpha: f64) -> String {
    format!("rgba({},{},{},{alpha})", rgb[0], rgb[1], rgb[2])
}

fn mix(a: Rgb, b: Rgb, amount: f64) -> Rgb {
    let m = |x: u8, y: u8| (f64::from(x) + (f64::from(y) - f64::from(x)) * amount).round() as u8;
    [m(a[0], b[0]), m(a[1], b[1]), m(a[2], b[2])]
}

fn to_linear(channel: u8) -> f64 {
    let c = f64::from(channel) / 255.0;
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn from_linear(c: f64) -> f64 {
    if c <= 0.003_130_8 {
        12.92 * c
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    }
}

fn luminance(rgb: Rgb) -> f64 {
    0.2126 * to_linear(rgb[0]) + 0.7152 * to_linear(rgb[1]) + 0.0722 * to_linear(rgb[2])
}

const WHITE: [f64; 3] = [0.950_47, 1.0, 1.088_83];

fn lab_f(t: f64) -> f64 {
    if t > 216.0 / 24389.0 {
        t.cbrt()
    } else {
        (24389.0 / 27.0 * t + 16.0) / 116.0
    }
}

fn lab_f_inv(f: f64) -> f64 {
    let cube = f * f * f;
    if cube > 216.0 / 24389.0 {
        cube
    } else {
        (116.0 * f - 16.0) / (24389.0 / 27.0)
    }
}

/// sRGB to CIE LCh(ab): lightness, chroma, hue in degrees.
pub fn rgb_to_lch(rgb: Rgb) -> (f64, f64, f64) {
    let [r, g, b] = rgb.map(to_linear);
    let x = (0.412_456_4 * r + 0.357_576_1 * g + 0.180_437_5 * b) / WHITE[0];
    let y = (0.212_672_9 * r + 0.715_152_2 * g + 0.072_175 * b) / WHITE[1];
    let z = (0.019_333_9 * r + 0.119_192 * g + 0.950_304_1 * b) / WHITE[2];
    let (fx, fy, fz) = (lab_f(x), lab_f(y), lab_f(z));
    let (l, a, bb) = (116.0 * fy - 16.0, 500.0 * (fx - fy), 200.0 * (fy - fz));
    (l, a.hypot(bb), bb.atan2(a).to_degrees().rem_euclid(360.0))
}

/// The linear sRGB channels of an LCh colour, possibly out of gamut.
fn lch_to_linear(l: f64, c: f64, h: f64) -> [f64; 3] {
    let (a, b) = (c * h.to_radians().cos(), c * h.to_radians().sin());
    let fy = (l + 16.0) / 116.0;
    let (fx, fz) = (fy + a / 500.0, fy - b / 200.0);
    let (x, y, z) = (
        lab_f_inv(fx) * WHITE[0],
        lab_f_inv(fy) * WHITE[1],
        lab_f_inv(fz) * WHITE[2],
    );
    [
        3.240_454_2 * x - 1.537_138_5 * y - 0.498_531_4 * z,
        -0.969_266 * x + 1.876_010_8 * y + 0.041_556 * z,
        0.055_643_4 * x - 0.204_025_9 * y + 1.057_225_2 * z,
    ]
}

/// LCh to sRGB, lowering the chroma until the colour fits the gamut.
pub fn lch_to_rgb(l: f64, c: f64, h: f64) -> Rgb {
    let fits = |c: f64| {
        lch_to_linear(l, c, h)
            .iter()
            .all(|v| (-1e-4..=1.0001).contains(v))
    };
    let chroma = if fits(c) {
        c
    } else {
        let (mut low, mut high) = (0.0, c);
        for _ in 0..24 {
            let mid = (low + high) / 2.0;
            if fits(mid) {
                low = mid;
            } else {
                high = mid;
            }
        }
        low
    };
    lch_to_linear(l, chroma, h).map(|v| (from_linear(v.clamp(0.0, 1.0)) * 255.0).round() as u8)
}

/// What the settings screen shows besides the look.
pub struct Prefs<'a> {
    pub lang: crate::i18n::Lang,
    /// "system", "light" or "dark".
    pub theme: &'a str,
    pub dark: bool,
    pub look: &'a Look,
    pub style: Style,
    /// Whether scripts are type checked as they are edited.
    pub typecheck: bool,
    /// Whether the page runs in a host app that can follow the language
    /// (its own dialogs and messages).
    pub host: bool,
    /// More sections from the host's features (GitHub on Windows), as
    /// HTML; empty for none.
    pub extra: &'a str,
}

const SAMPLE: &str = "-- Greets every player\nlocal Players = game:GetService(\"Players\")\n\nlocal function greet(player: Player)\n\tprint(`Hello, {player.Name}!`, 42, true)\nend\n\nPlayers.PlayerAdded:Connect(greet)\nself.count += 1";

/// The settings screen.
pub fn screen(prefs: &Prefs) -> String {
    use crate::i18n::Lang;
    let mut out = String::new();
    out.push_str("<section class=\"screen\" data-screen=\"settings\"><header class=\"top-bar\"><div class=\"row\">");
    out.push_str(&icon_btn(
        "settings-back",
        s::ARROW_BACK,
        tr!("Назад", "Back"),
        "",
    ));
    let _ = write!(
        out,
        "<div class=\"titles\"><div class=\"title\">{}</div></div></div></header><div class=\"scroll\"><div class=\"settings\">",
        tr!("Настройки", "Settings")
    );

    // Language.
    let _ = write!(
        out,
        "<div class=\"section-title\">{}Язык · Language</div><div class=\"list card\">",
        icon(s::LANGUAGE)
    );
    for lang in [Lang::Ru, Lang::En] {
        let on = prefs.lang == lang;
        let _ = write!(
            out,
            "<button class=\"li st opt{}\" data-act=\"set-lang\" data-key=\"{}\"><span class=\"radio{}\"></span><span class=\"txt\"><div class=\"head\">{}</div></span></button>",
            if on { " on" } else { "" },
            lang.code(),
            if on { " on" } else { "" },
            lang.native_name()
        );
    }
    out.push_str("</div>");

    // Theme.
    let _ = write!(
        out,
        "<div class=\"section-title\">{}{}</div><div class=\"seg\">",
        icon(s::CONTRAST),
        tr!("Тема", "Theme")
    );
    for (key, glyph, label) in [
        ("system", s::CONTRAST, tr!("Как в системе", "System")),
        ("light", s::LIGHT_MODE, tr!("Светлая", "Light")),
        ("dark", s::DARK_MODE, tr!("Тёмная", "Dark")),
    ] {
        let _ = write!(
            out,
            "<button class=\"seg-btn st{}\" data-act=\"set-theme\" data-key=\"{key}\">{}{label}</button>",
            if prefs.theme == key { " on" } else { "" },
            icon(glyph)
        );
    }
    out.push_str("</div>");

    // The program's style.
    let _ = write!(
        out,
        "<div class=\"section-title\">{}{}</div><div class=\"styles\">",
        icon(s::STYLE),
        tr!("Стиль программы", "Program style")
    );
    for style in Style::ALL {
        let on = prefs.style == style;
        let _ = write!(
            out,
            "<button class=\"style-card st{}\" data-act=\"set-style\" data-key=\"{}\"><span class=\"pv pv-{}\"><i class=\"pv-bar\"></i><i class=\"pv-side\"></i><i class=\"pv-code\"><b></b><b></b><b></b></i></span><span class=\"sc-t\">{}{}</span><span class=\"sc-d\">{}</span></button>",
            if on { " on" } else { "" },
            style.key(),
            style.key(),
            if on { icon(s::CHECK) } else { String::new() },
            style.label(),
            style.description()
        );
    }
    out.push_str("</div>");

    // Interface colour.
    let look = prefs.look;
    let _ = write!(
        out,
        "<div class=\"section-title\">{}{}</div><div class=\"card pad\"><div class=\"swatches\">",
        icon(s::FORMAT_PAINT),
        tr!("Цвет интерфейса", "Interface colour")
    );
    let current = look.accent.map(hex);
    for (index, (colour, ru, en)) in ACCENTS.iter().enumerate() {
        let on = match &current {
            None => index == 0,
            Some(current) => current == colour,
        };
        let label = if crate::i18n::en() { en } else { ru };
        let shown = hex(Palette::new(parse_hex(colour).unwrap_or([0; 3]), prefs.dark).primary());
        let _ = write!(
            out,
            "<button class=\"swatch st{}\" data-act=\"set-accent\" data-key=\"{}\" title=\"{label}\" aria-label=\"{label}\" style=\"--sw:{}\">{}</button>",
            if on { " on" } else { "" },
            if index == 0 { "" } else { colour },
            if index == 0 {
                prefs.style.default_accent(prefs.dark).to_string()
            } else {
                shown
            },
            if on { icon(s::CHECK) } else { String::new() }
        );
    }
    let custom = current
        .as_deref()
        .filter(|c| !ACCENTS.iter().any(|a| a.0 == *c));
    let _ = write!(
        out,
        "<button class=\"swatch custom st{}\" data-act=\"pick-color\" data-key=\"set-accent\" title=\"{t}\" aria-label=\"{t}\"{}>{}<input type=\"hidden\" id=\"set-accent\" value=\"{}\"></button></div><div class=\"t-body-s muted\">{}</div></div>",
        if custom.is_some() { " on" } else { "" },
        custom.map_or_else(String::new, |c| format!(" style=\"--sw:{c}\"")),
        icon(if custom.is_some() { s::CHECK } else { s::COLORS }),
        // The picker starts on the colour in use now.
        current
            .as_deref()
            .unwrap_or_else(|| prefs.style.default_accent(prefs.dark)),
        if prefs.style.takes_palette() {
            tr!(
                "Из одного цвета строится вся палитра Material You — для светлой и тёмной темы. Последний кружок — любой цвет на квадратной палитре.",
                "One colour builds the whole Material You palette, for light and dark. The last circle picks any colour on a square palette."
            )
        } else {
            tr!(
                "Цвет акцента этого стиля: кнопки, выделение, переключатели. Последний кружок — любой цвет на квадратной палитре.",
                "This style's accent: buttons, selection, switches. The last circle picks any colour on a square palette."
            )
        },
        t = tr!("Свой цвет", "Custom colour"),
    );

    // Editor colours.
    let _ = write!(
        out,
        "<div class=\"section-title\">{}{}</div><div class=\"card pad\"><div class=\"chips\">",
        icon(s::CODE),
        tr!("Цвета редактора", "Editor colours")
    );
    for syntax in Syntax::ALL {
        let on = look.syntax == syntax && look.overrides.is_empty();
        let _ = write!(
            out,
            "<button class=\"chip st{}\" data-act=\"set-syntax\" data-key=\"{}\">{}{}</button>",
            if on { " selected" } else { "" },
            syntax.key(),
            if on { icon(s::CHECK) } else { String::new() },
            syntax.label()
        );
    }
    out.push_str("</div><pre class=\"code-sample\">");
    let mut state = crate::highlight::State::default();
    for line in SAMPLE.split('\n') {
        state = crate::highlight::render_line(line, state, &mut out);
        out.push('\n');
    }
    out.push_str("</pre><div class=\"tokens\">");
    for (_, key, ru, en) in TOKENS {
        let colour = look.token_colour_in(key, prefs.dark, prefs.style);
        let changed = look.overrides.iter().any(|o| o.0 == key);
        let _ = write!(
            out,
            "<button class=\"token st{}\" data-act=\"pick-color\" data-key=\"set-syn-{key}\"><i class=\"tok-sw\" style=\"--sw:{colour}\"></i><input type=\"hidden\" id=\"set-syn-{key}\" value=\"{colour}\"><span>{}</span></button>",
            if changed { " changed" } else { "" },
            esc(if crate::i18n::en() { en } else { ru })
        );
    }
    let _ = write!(
        out,
        "</div><div class=\"t-body-s muted\">{}</div></div>",
        tr!(
            "Цвет, выбранный вручную, действует и в светлой, и в тёмной теме.",
            "A colour picked by hand applies to both light and dark."
        )
    );

    // Script checking.
    let _ = write!(
        out,
        "<div class=\"section-title\">{}{}</div><div class=\"list card\"><button class=\"li st opt\" data-act=\"set-typecheck\"><span class=\"txt\"><div class=\"head\">{}</div><div class=\"sup\">{}</div></span><span class=\"switch{}\" role=\"switch\" aria-checked=\"{}\"></span></button></div>",
        icon(s::DATA_CHECK),
        tr!("Проверка кода", "Code checking"),
        tr!("Проверка типов Luau", "Luau type checking"),
        tr!(
            "Ошибки подчёркиваются прямо в коде, как в Studio. Полная проверка — со строкой --!strict в начале скрипта. Занимает около 200 МБ памяти.",
            "Errors are underlined in the code, as in Studio. Add --!strict at the top of a script for the full check. Takes about 200 MB of memory."
        ),
        if prefs.typecheck { " on" } else { "" },
        prefs.typecheck
    );
    out.push_str(prefs.extra);

    let _ = write!(
        out,
        "<div class=\"actions-row\"><button class=\"btn outlined has-icon st\" data-act=\"set-reset\"{}>{}{}</button></div>",
        if look.is_default() { " disabled" } else { "" },
        icon(s::RESTART_ALT),
        tr!("Сбросить цвета", "Reset colours")
    );
    if !prefs.host {
        let _ = write!(
            out,
            "<div class=\"t-body-s muted center\">{}</div>",
            tr!(
                "Настройки хранятся в этом браузере.",
                "Settings are kept in this browser."
            )
        );
    }
    out.push_str("</div></div></section>");
    out
}

// ---- the square colour picker ------------------------------------------

/// `rgb` as hue (0–360), saturation and value (0–1).
pub fn rgb_to_hsv(rgb: Rgb) -> (f64, f64, f64) {
    let [r, g, b] = rgb.map(|c| f64::from(c) / 255.0);
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let delta = max - min;
    let hue = if delta == 0.0 {
        0.0
    } else if max == r {
        60.0 * ((g - b) / delta).rem_euclid(6.0)
    } else if max == g {
        60.0 * ((b - r) / delta + 2.0)
    } else {
        60.0 * ((r - g) / delta + 4.0)
    };
    let saturation = if max == 0.0 { 0.0 } else { delta / max };
    (hue, saturation, max)
}

/// The colour at hue `h` (0–360), saturation `s` and value `v` (0–1).
pub fn hsv_to_rgb(h: f64, s: f64, v: f64) -> Rgb {
    let h = h.rem_euclid(360.0);
    let s = s.clamp(0.0, 1.0);
    let v = v.clamp(0.0, 1.0);
    let c = v * s;
    let x = c * (1.0 - ((h / 60.0).rem_euclid(2.0) - 1.0).abs());
    let m = v - c;
    let (r, g, b) = match (h / 60.0) as u32 {
        0 => (c, x, 0.0),
        1 => (x, c, 0.0),
        2 => (0.0, c, x),
        3 => (0.0, x, c),
        4 => (x, 0.0, c),
        _ => (c, 0.0, x),
    };
    [r, g, b].map(|channel| ((channel + m) * 255.0).round() as u8)
}

/// Colours one tap away under the square.
const QUICK_COLOURS: [&str; 12] = [
    "#e53935", "#fb8c00", "#fdd835", "#43a047", "#00897b", "#00acc1", "#1e88e5", "#3949ab",
    "#8e24aa", "#d81b60", "#6d4c41", "#757575",
];

/// The picker: a saturation × brightness square for the hue on the bar
/// under it, the hex code, the colour before and quick colours. `rgb` is
/// where it starts.
pub fn color_picker(title: &str, rgb: Rgb) -> String {
    let old = hex(rgb);
    let mut quick = String::new();
    for colour in QUICK_COLOURS {
        let _ = write!(
            quick,
            "<button class=\"cp-q st\" data-act=\"pick-quick\" data-key=\"{colour}\" style=\"--sw:{colour}\" aria-label=\"{colour}\"></button>"
        );
    }
    format!(
        "<div class=\"scrim cp-scrim\" data-act=\"pick-cancel\"></div><div class=\"cpick\" role=\"dialog\" aria-label=\"{t}\"><div class=\"cp-head\">{t}</div><div class=\"cp-sv\" id=\"cp-sv\"><i class=\"cp-dot\" id=\"cp-dot\"></i></div><div class=\"cp-hue\" id=\"cp-hue\"><i class=\"cp-knob\" id=\"cp-knob\"></i></div><div class=\"cp-row\"><button class=\"cp-old st\" data-act=\"pick-quick\" data-key=\"{old}\" style=\"--sw:{old}\" title=\"{was}\" aria-label=\"{was}\"></button><i class=\"cp-new\" id=\"cp-new\" style=\"--sw:{old}\"></i><label class=\"field cp-hexf\"><input id=\"cp-hex\" value=\"{old}\" maxlength=\"7\" autocomplete=\"off\" autocapitalize=\"off\" spellcheck=\"false\"><span class=\"lbl\">HEX</span></label></div><div class=\"cp-quick\">{quick}</div><div class=\"d-actions\"><button class=\"btn text st\" data-act=\"pick-cancel\">{cancel}</button><button class=\"btn filled st\" data-act=\"pick-ok\">{ok}</button></div></div>",
        t = esc(title),
        was = tr!("Как было", "As it was"),
        cancel = tr!("Отмена", "Cancel"),
        ok = tr!("Готово", "Done"),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn look_round_trips_through_storage() {
        let mut look = Look {
            accent: Some([0x33, 0x5f, 0xff]),
            syntax: Syntax::Monokai,
            overrides: Vec::new(),
        };
        look.set_override("kw", Some([255, 0, 0]));
        let text = look.serialize();
        assert_eq!(text, "accent=#335fff;syn=monokai;kw=#ff0000");
        assert_eq!(Look::parse(&text), look);
        assert_eq!(
            Look::parse("junk;accent=#zz;kw=#00ff00").overrides,
            vec![("kw", [0, 255, 0])]
        );
        assert!(Look::parse("").is_default());
        assert_eq!(Look::default().css(), "");
    }

    #[test]
    fn token_swatches_follow_the_style() {
        let look = Look::default();
        assert_eq!(look.token_colour_in("kw", false, Style::Studio), "#00007f");
        assert_eq!(look.token_colour_in("bg", true, Style::Ide), "#0d1117");
        let picked = Look {
            syntax: Syntax::Monokai,
            ..Look::default()
        };
        assert_eq!(
            picked.token_colour_in("kw", false, Style::Studio),
            "#f92672"
        );
    }

    #[test]
    fn hsv_round_trips() {
        for rgb in [
            [0, 0, 0],
            [255, 255, 255],
            [255, 0, 0],
            [16, 99, 197],
            [51, 222, 89],
            [200, 30, 160],
        ] {
            let (h, s, v) = rgb_to_hsv(rgb);
            assert_eq!(hsv_to_rgb(h, s, v), rgb, "{rgb:?}");
        }
        assert_eq!(hsv_to_rgb(120.0, 1.0, 1.0), [0, 255, 0]);
        assert_eq!(hsv_to_rgb(360.0, 1.0, 1.0), [255, 0, 0]);
        let html = color_picker("Цвет", [16, 99, 197]);
        assert!(html.contains("id=\"cp-sv\"") && html.contains("value=\"#1063c5\""));
    }

    #[test]
    fn every_style_takes_the_accent() {
        let look = Look {
            accent: Some([0x33, 0x5f, 0xff]),
            syntax: Syntax::Theme,
            overrides: Vec::new(),
        };
        let material = look.css_for(Style::Material);
        assert!(material.contains("--primary:") && material.contains("--surface:"));
        // The other styles keep their surfaces and take the accent.
        let ide = look.css_for(Style::Ide);
        assert!(ide.contains("--primary:") && ide.contains("--on-primary:"));
        assert!(!ide.contains("--surface:"));
        assert!(look.css_for(Style::Studio).contains("--status-bg:"));
        let mono = Look {
            syntax: Syntax::Monokai,
            ..look
        };
        let css = mono.css_for(Style::Fluent);
        assert!(css.starts_with(":root:root:root{"));
        assert!(!css.contains("--surface:"));
        let plain = Look {
            accent: None,
            ..mono.clone()
        };
        assert!(!plain.css_for(Style::Fluent).contains("--primary:"));
        for style in Style::ALL {
            assert_eq!(Style::from_key(style.key()), style);
        }
        assert_eq!(Style::from_key("junk"), Style::Material);
    }

    #[test]
    fn colour_space_round_trip() {
        for rgb in [
            [51, 95, 255],
            [59, 105, 57],
            [0, 0, 0],
            [255, 255, 255],
            [200, 30, 40],
        ] {
            let (l, c, h) = rgb_to_lch(rgb);
            let back = lch_to_rgb(l, c, h);
            for i in 0..3 {
                assert!(
                    (i32::from(back[i]) - i32::from(rgb[i])).abs() <= 1,
                    "{rgb:?} -> {back:?}"
                );
            }
        }
    }

    #[test]
    fn palette_has_the_right_contrast() {
        for dark in [false, true] {
            let palette = Palette::new([0x33, 0x5f, 0xff], dark);
            let roles: std::collections::HashMap<_, _> = palette.roles().into_iter().collect();
            let lum = |name: &str| luminance(parse_hex(&roles[name]).unwrap());
            let contrast = |a: f64, b: f64| (a.max(b) + 0.05) / (a.min(b) + 0.05);
            assert!(contrast(lum("primary"), lum("on-primary")) > 4.5);
            assert!(contrast(lum("surface"), lum("on-surface")) > 7.0);
            assert_eq!(dark, lum("surface") < 0.2);
        }
        // The default-coloured look only adds what it changes.
        let look = Look {
            syntax: Syntax::Studio,
            ..Look::default()
        };
        let css = look.css();
        assert!(css.contains("--syn-keyword:#0000ff;"));
        // Styles other than Material keep their own surfaces but take the
        // accent (changing the style mustn't make the colour stop working).
        let accented = Look {
            accent: Some([0x33, 0x5f, 0xff]),
            ..Look::default()
        };
        assert!(accented.css_for(Style::Material).contains("--surface:"));
        let fluent = accented.css_for(Style::Fluent);
        assert!(fluent.contains("--primary:") && !fluent.contains("--surface:"));
        assert!(css.contains("--syn-keyword:#f86d7c;"));
        assert!(!css.contains("--primary:"));
    }

    #[test]
    fn settings_screen_marks_the_current_choices() {
        let look = Look {
            accent: Some([0x10, 0x63, 0xc5]),
            ..Look::default()
        };
        let html = screen(&Prefs {
            lang: crate::i18n::Lang::Ru,
            theme: "dark",
            dark: true,
            look: &look,
            style: Style::Ide,
            typecheck: true,
            host: true,
            extra: "",
        });
        assert!(html.contains("class=\"style-card st on\" data-act=\"set-style\" data-key=\"ide\""));
        assert!(html.contains("class=\"switch on\""));
        assert!(html.contains("data-act=\"set-lang\" data-key=\"ru\""));
        assert!(html.contains("class=\"seg-btn st on\" data-act=\"set-theme\" data-key=\"dark\""));
        assert!(
            html.contains("class=\"swatch st on\" data-act=\"set-accent\" data-key=\"#1063c5\"")
        );
        assert!(html.contains("id=\"set-syn-kw\""));
        assert!(html.contains("s-kw"));
    }
}
