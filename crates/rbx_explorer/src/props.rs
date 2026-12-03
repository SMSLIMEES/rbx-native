//! The Properties sheet's content: an instance's stored properties grouped
//! by the API dump's categories, as Studio groups them, each value written
//! out the way Studio's panel shows it, plus its attributes and tags.

use std::collections::BTreeMap;

use rbx_dom::{BrickColor, CFrameData, Color3Data, Content, Ref, UDim, Variant, WeakDom};
use rbx_reflection::ReflectionDatabase;

/// How a value is drawn.
#[derive(Clone, Debug, PartialEq)]
pub enum Value {
    Text(String),
    /// Numbers and vectors, set in the code font.
    Mono(String),
    Bool(bool),
    /// A colour swatch and its description.
    Color([u8; 3], String),
    /// A reference to another instance: its name, or nothing.
    Ref(Option<Ref>, String),
}

/// How a property is edited (what dialog a tap opens).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    /// Shown only.
    None,
    Bool,
    Text,
    Int,
    Float,
    Vector2,
    Vector3,
    /// `Color3` or `Color3uint8`.
    Color,
    BrickColor,
    /// One of an enum's items; the enum's name.
    Enum(String),
    UDim,
    UDim2,
    /// Position and orientation (degrees).
    CFrame,
    NumberRange,
    /// An asset URL (`rbxassetid://…`).
    Content,
}

impl Edit {
    /// How many input fields the edit dialog shows, and their labels.
    pub fn labels(&self) -> &'static [&'static str] {
        match self {
            Edit::None | Edit::Bool | Edit::Enum(_) | Edit::BrickColor => &[],
            Edit::Text | Edit::Content => tr!(&["Значение"], &["Value"]),
            Edit::Int | Edit::Float => tr!(&["Число"], &["Number"]),
            Edit::Vector2 => &["X", "Y"],
            Edit::Vector3 => &["X", "Y", "Z"],
            Edit::Color => &["R", "G", "B"],
            Edit::UDim => &["Scale", "Offset"],
            Edit::UDim2 => &["X Scale", "X Offset", "Y Scale", "Y Offset"],
            Edit::CFrame => tr!(
                &["X", "Y", "Z", "Поворот X°", "Поворот Y°", "Поворот Z°"],
                &["X", "Y", "Z", "Rotation X°", "Rotation Y°", "Rotation Z°"]
            ),
            Edit::NumberRange => tr!(&["Мин", "Макс"], &["Min", "Max"]),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Property {
    pub name: String,
    pub value: Value,
    /// What to pass to [`crate::edit`] to change it: the property's name,
    /// or the attribute's.
    pub key: String,
    pub edit: Edit,
    /// Whether the file stores it (otherwise it is the class default).
    pub stored: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub title: String,
    pub properties: Vec<Property>,
}

/// Studio's own category order; anything else follows alphabetically.
const CATEGORY_ORDER: &[&str] = &[
    "Data",
    "Appearance",
    "Text",
    "Image",
    "Behavior",
    "Part",
    "Collision",
    "Transform",
    "Pivot",
    "Surface",
    "Surface Inputs",
    "Shape",
    "Assembly",
    "Character",
    "Controls",
    "Camera",
    "Physics",
    "Sound",
    "Emission",
    "Motion",
    "Particles",
    "Scripting",
    "Localization",
    "State",
    "Size",
    "Position",
    "Layout",
    "Rendering",
];

/// Properties a file stores that are not worth a row: the script text (it
/// has its own screen) and the raw blobs shown below as attributes/tags.
const SKIPPED: &[&str] = &[
    "Source",
    "Tags",
    "AttributesSerialize",
    "Attributes",
    "ScriptGuid",
];

/// Titles for the categories (Studio's own names in English).
fn category_title(category: &str) -> String {
    if crate::i18n::en() {
        return category.to_string();
    }
    match category {
        "Data" => "Данные",
        "Appearance" => "Внешний вид",
        "Text" => "Текст",
        "Image" => "Изображение",
        "Behavior" => "Поведение",
        "Part" => "Деталь",
        "Collision" => "Столкновения",
        "Transform" => "Трансформация",
        "Pivot" => "Опорная точка",
        "Surface" => "Поверхность",
        "Shape" => "Форма",
        "Assembly" => "Сборка",
        "Character" => "Персонаж",
        "Controls" => "Управление",
        "Camera" => "Камера",
        "Physics" => "Физика",
        "Sound" => "Звук",
        "Emission" => "Излучение",
        "Motion" => "Движение",
        "Particles" => "Частицы",
        "Scripting" => "Скрипт",
        "Localization" => "Локализация",
        "State" => "Состояние",
        "Layout" => "Разметка",
        "Rendering" => "Отрисовка",
        "Size" => "Размер",
        "Position" => "Позиция",
        "Other" => "Прочее",
        other => other,
    }
    .to_string()
}

/// Every group of `referent`'s sheet, in order.
pub fn sheet(dom: &WeakDom, referent: Ref) -> Vec<Group> {
    let Some(instance) = dom.get(referent) else {
        return Vec::new();
    };
    let database = ReflectionDatabase::shared();
    let class = instance.class();
    let mut groups: BTreeMap<(usize, String), Vec<Property>> = BTreeMap::new();
    let rank = |category: &str| {
        CATEGORY_ORDER
            .iter()
            .position(|known| *known == category)
            .unwrap_or(CATEGORY_ORDER.len())
    };

    let data = (rank("Data"), "Data".to_string());
    let name_edit = Edit::Text;
    groups.entry(data.clone()).or_default().extend([
        Property {
            name: "Name".into(),
            value: Value::Text(instance.name().to_string()),
            key: "Name".into(),
            edit: name_edit,
            stored: true,
        },
        Property {
            name: "ClassName".into(),
            value: Value::Text(class.to_string()),
            key: "ClassName".into(),
            edit: Edit::None,
            stored: true,
        },
    ]);
    if let Some(source) = instance.properties().get("Source") {
        let text = match source {
            Variant::String(text) => text.clone(),
            Variant::Unknown { raw, .. } => String::from_utf8_lossy(raw).into_owned(),
            _ => String::new(),
        };
        let lines = crate::textops::line_count(&text);
        groups.entry(data.clone()).or_default().push(Property {
            name: "Source".into(),
            value: Value::Text(format!(
                "{} · {}",
                plural(lines, "строка", "строки", "строк"),
                human_bytes(text.len())
            )),
            key: "Source".into(),
            edit: Edit::None,
            stored: true,
        });
    }

    let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
    let add = |groups: &mut BTreeMap<(usize, String), Vec<Property>>,
               name: &str,
               value: &Variant,
               stored: bool| {
        let descriptor = database.resolve_property(class, name);
        let visible = descriptor.is_some_and(|d| !d.is_hidden());
        let category = match descriptor {
            Some(descriptor) if visible => descriptor.category.as_str(),
            _ => "Other",
        };
        let value_type = descriptor.map(|descriptor| descriptor.value_type.as_str());
        // `CanSave: false` often only means the file keeps it under another
        // name (`size`, `Color3uint8`): that one is written instead.
        let read_only = descriptor.is_some_and(|d| {
            d.tags.iter().any(|tag| tag == "ReadOnly")
                || (d.is_read_only()
                    && !database
                        .stored_names(class, name)
                        .iter()
                        .any(|stored| *stored != name))
        });
        let key_rank = if category == "Other" {
            usize::MAX
        } else {
            rank(category)
        };
        groups
            .entry((key_rank, category.to_string()))
            .or_default()
            .push(Property {
                name: name.to_string(),
                value: describe(dom, value, value_type),
                key: name.to_string(),
                edit: if read_only {
                    Edit::None
                } else {
                    edit_for(value, value_type)
                },
                stored,
            });
    };

    for (key, value) in instance.properties() {
        if SKIPPED.contains(&key.as_str()) {
            continue;
        }
        let name = database.canonical_name(class, key);
        if name == "Name" || !seen.insert(name.to_string()) {
            continue;
        }
        add(&mut groups, name, value, true);
    }
    // What the file leaves out reads as the class default: Studio lists
    // those too, and a new instance has nothing stored at all.
    for (name, value) in database.default_values(class) {
        let name = database.canonical_name(class, name);
        if SKIPPED.contains(&name) || name == "Name" || seen.contains(name) {
            continue;
        }
        let Some(descriptor) = database.resolve_property(class, name) else {
            continue;
        };
        if descriptor.is_hidden() || descriptor.is_deprecated() {
            continue;
        }
        seen.insert(name.to_string());
        add(&mut groups, name, value, false);
    }

    groups
        .into_iter()
        .map(|((_, category), mut properties)| {
            if category != "Data" {
                properties.sort_by(|a, b| a.name.cmp(&b.name));
            }
            Group {
                title: category_title(&category),
                properties,
            }
        })
        .collect()
}

/// The instance's attributes, by name.
pub fn attributes(dom: &WeakDom, referent: Ref) -> Vec<Property> {
    let Some(instance) = dom.get(referent) else {
        return Vec::new();
    };
    instance
        .attributes()
        .into_iter()
        .map(|(name, value)| Property {
            value: describe(dom, &value, None),
            edit: match &value {
                Variant::Enum(_) => Edit::None,
                value => edit_for(value, None),
            },
            key: name.clone(),
            name,
            stored: true,
        })
        .collect()
}

/// How `value` (of the dump's `value_type`) is edited.
pub fn edit_for(value: &Variant, value_type: Option<&str>) -> Edit {
    match value {
        Variant::Bool(_) => Edit::Bool,
        Variant::String(_) => Edit::Text,
        Variant::Int32(_) | Variant::Int64(_) => Edit::Int,
        Variant::Float32(_) | Variant::Float64(_) => Edit::Float,
        Variant::Vector2(_) => Edit::Vector2,
        Variant::Vector3(_) | Variant::Vector3int16 { .. } => Edit::Vector3,
        Variant::Color3(_) | Variant::Color3uint8 { .. } => Edit::Color,
        Variant::BrickColor(_) => Edit::BrickColor,
        Variant::Enum(_) => match value_type {
            Some(name) if ReflectionDatabase::shared().enum_items(name).is_some() => {
                Edit::Enum(name.to_string())
            }
            _ => Edit::None,
        },
        Variant::UDim(_) => Edit::UDim,
        Variant::UDim2(_) => Edit::UDim2,
        Variant::CFrame(_) => Edit::CFrame,
        Variant::NumberRange(_) => Edit::NumberRange,
        Variant::Content(Content::None | Content::Uri(_)) => Edit::Content,
        _ => Edit::None,
    }
}

/// The edit dialog's fields, filled from `value`.
pub fn fields(value: &Variant) -> Vec<String> {
    let n = |value: f32| number_exact(f64::from(value));
    match value {
        Variant::String(text) => vec![text.clone()],
        Variant::Content(Content::Uri(uri)) => vec![uri.clone()],
        Variant::Content(_) => vec![String::new()],
        Variant::Int32(v) => vec![v.to_string()],
        Variant::Int64(v) => vec![v.to_string()],
        Variant::Float32(v) => vec![n(*v)],
        Variant::Float64(v) => vec![number_exact(*v)],
        Variant::Vector2(v) => vec![n(v.x), n(v.y)],
        Variant::Vector3(v) => vec![n(v.x), n(v.y), n(v.z)],
        Variant::Vector3int16 { x, y, z } => vec![x.to_string(), y.to_string(), z.to_string()],
        Variant::Color3(color) => color8(color).iter().map(u8::to_string).collect(),
        Variant::Color3uint8 { r, g, b } => vec![r.to_string(), g.to_string(), b.to_string()],
        Variant::UDim(u) => vec![n(u.scale), u.offset.to_string()],
        Variant::UDim2(u) => vec![
            n(u.x.scale),
            u.x.offset.to_string(),
            n(u.y.scale),
            u.y.offset.to_string(),
        ],
        Variant::CFrame(c) => {
            let [x, y, z] = orientation(c);
            vec![
                n(c.position.x),
                n(c.position.y),
                n(c.position.z),
                number(x),
                number(y),
                number(z),
            ]
        }
        Variant::NumberRange(r) => vec![n(r.min), n(r.max)],
        _ => Vec::new(),
    }
}

/// A number as typed: `1,5` and `1.5` alike, simple sums like `4*2`.
pub fn parse_number(text: &str) -> Result<f64, String> {
    let text = text.trim().replace(',', ".").replace('−', "-");
    if text.is_empty() {
        return Err(tr!("пустое поле", "empty field").into());
    }
    if let Ok(value) = text.parse::<f64>() {
        return Ok(value);
    }
    // One operator between two numbers: `16*4`, `10/3`, `-2+5`.
    for op in ['+', '*', '/', '-'] {
        if let Some(at) = text[1..].rfind(op).map(|at| at + 1) {
            let (left, right) = (&text[..at], &text[at + 1..]);
            if let (Ok(a), Ok(b)) = (left.trim().parse::<f64>(), right.trim().parse::<f64>()) {
                return Ok(match op {
                    '+' => a + b,
                    '-' => a - b,
                    '*' => a * b,
                    _ => a / b,
                });
            }
        }
    }
    Err(trf!("«{text}» — не число", "“{text}” is not a number"))
}

/// The value the edit dialog's `fields` describe.
pub fn parse(edit: &Edit, fields: &[String]) -> Result<Variant, String> {
    let get = |index: usize| -> Result<f64, String> {
        let text = fields
            .get(index)
            .ok_or(tr!("не хватает полей", "missing fields"))?;
        parse_number(text)
    };
    let f = |index: usize| get(index).map(|v| v as f32);
    Ok(match edit {
        Edit::None | Edit::Enum(_) | Edit::BrickColor => {
            return Err(tr!("не редактируется", "not editable").into())
        }
        Edit::Bool => Variant::Bool(fields.first().is_some_and(|v| v == "true")),
        Edit::Text => Variant::String(fields.first().cloned().unwrap_or_default()),
        Edit::Content => {
            let text = fields
                .first()
                .map(|t| t.trim().to_string())
                .unwrap_or_default();
            // A bare number is an asset id.
            let text = if !text.is_empty() && text.chars().all(|ch| ch.is_ascii_digit()) {
                format!("rbxassetid://{text}")
            } else {
                text
            };
            Variant::Content(if text.is_empty() {
                Content::None
            } else {
                Content::Uri(text)
            })
        }
        Edit::Int => {
            let value = get(0)?;
            if value.fract() != 0.0 {
                return Err(tr!("нужно целое число", "a whole number is needed").into());
            }
            Variant::Int64(value as i64)
        }
        Edit::Float => Variant::Float64(get(0)?),
        Edit::Vector2 => Variant::Vector2(rbx_dom::Vector2Data { x: f(0)?, y: f(1)? }),
        Edit::Vector3 => Variant::Vector3(rbx_dom::Vector3Data {
            x: f(0)?,
            y: f(1)?,
            z: f(2)?,
        }),
        Edit::Color => {
            let first = fields.first().map(|t| t.trim()).unwrap_or_default();
            let rgb = if let Some(hex) = first.strip_prefix('#') {
                parse_hex(hex).ok_or(tr!("цвет в виде #RRGGBB", "a colour as #RRGGBB"))?
            } else {
                let channel = |index: usize| -> Result<u8, String> {
                    let value = get(index)?;
                    if !(0.0..=255.0).contains(&value) {
                        return Err(tr!(
                            "каналы цвета — от 0 до 255",
                            "colour channels go from 0 to 255"
                        )
                        .into());
                    }
                    Ok(value.round() as u8)
                };
                [channel(0)?, channel(1)?, channel(2)?]
            };
            Variant::Color3(Color3Data {
                r: f32::from(rgb[0]) / 255.0,
                g: f32::from(rgb[1]) / 255.0,
                b: f32::from(rgb[2]) / 255.0,
            })
        }
        Edit::UDim => Variant::UDim(UDim {
            scale: f(0)?,
            offset: get(1)?.round() as i32,
        }),
        Edit::UDim2 => Variant::UDim2(rbx_dom::UDim2 {
            x: UDim {
                scale: f(0)?,
                offset: get(1)?.round() as i32,
            },
            y: UDim {
                scale: f(2)?,
                offset: get(3)?.round() as i32,
            },
        }),
        Edit::CFrame => Variant::CFrame(CFrameData {
            position: rbx_dom::Vector3Data {
                x: f(0)?,
                y: f(1)?,
                z: f(2)?,
            },
            rotation: from_orientation(get(3)?, get(4)?, get(5)?),
        }),
        Edit::NumberRange => {
            let (min, max) = (f(0)?, f(1)?);
            if min > max {
                return Err(tr!(
                    "минимум больше максимума",
                    "the minimum is above the maximum"
                )
                .into());
            }
            Variant::NumberRange(rbx_dom::NumberRange { min, max })
        }
    })
}

fn parse_hex(hex: &str) -> Option<[u8; 3]> {
    if hex.len() != 6 || !hex.is_ascii() {
        return None;
    }
    let byte = |at: usize| u8::from_str_radix(&hex[at..at + 2], 16).ok();
    Some([byte(0)?, byte(2)?, byte(4)?])
}

/// `CFrame.fromOrientation(rx, ry, rz)` (degrees): Y, then X, then Z.
pub fn from_orientation(x: f64, y: f64, z: f64) -> [f32; 9] {
    let (sx, cx) = x.to_radians().sin_cos();
    let (sy, cy) = y.to_radians().sin_cos();
    let (sz, cz) = z.to_radians().sin_cos();
    // Ry * Rx * Rz, row-major like `CFrameData::rotation`.
    let m = [
        cy * cz + sy * sx * sz,
        -cy * sz + sy * sx * cz,
        sy * cx,
        cx * sz,
        cx * cz,
        -sx,
        -sy * cz + cy * sx * sz,
        sy * sz + cy * sx * cz,
        cy * cx,
    ];
    m.map(|v| {
        let v = v as f32;
        // Exact zeros and ones for the common right angles.
        if v.abs() < 1e-7 {
            0.0
        } else {
            v
        }
    })
}

/// A number as an edit field shows it: every digit it has, no trailing
/// zeros (unlike [`number`], which rounds for display).
fn number_exact(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{value:.0}");
    }
    let text = format!("{value}");
    // f32 widened to f64 shows noise (0.30000001192…): shorten it.
    let short = format!("{:.6}", value);
    let short = short
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string();
    if short.len() < text.len() && (short.parse::<f64>().unwrap_or(f64::NAN) - value).abs() < 1e-6 {
        short
    } else {
        text
    }
}

/// `count` with the noun form that goes with it. The forms are Russian;
/// in English the noun comes from `english`.
pub fn plural(count: usize, one: &str, few: &str, many: &str) -> String {
    if crate::i18n::en() {
        let (singular, plural) = english(one);
        let form = if count == 1 { singular } else { plural };
        return format!("{} {form}", group_digits(count));
    }
    let form = match (count % 10, count % 100) {
        (_, 11..=14) => many,
        (1, _) => one,
        (2..=4, _) => few,
        _ => many,
    };
    format!("{} {form}", group_digits(count))
}

/// The English singular and plural for a Russian noun given to `plural`.
fn english(one: &str) -> (&str, &str) {
    match one {
        "аккаунт" => ("account", "accounts"),
        "игра" => ("game", "games"),
        "объект" => ("object", "objects"),
        "плейс" => ("place", "places"),
        "скрипт" => ("script", "scripts"),
        "совпадение" => ("match", "matches"),
        "строка" => ("line", "lines"),
        "точка" => ("point", "points"),
        "дочерний объект" => ("child", "children"),
        "версия" => ("version", "versions"),
        other => (other, other),
    }
}

/// `1234567` as `1 234 567` (with narrow no-break spaces).
pub fn group_digits(count: usize) -> String {
    let digits = count.to_string();
    let mut out = String::new();
    for (index, digit) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index).is_multiple_of(3) {
            out.push('\u{202f}');
        }
        out.push(digit);
    }
    out
}

/// A byte count in readable units, `4,2 МБ` (`4.2 MB` in English).
pub fn human_bytes(bytes: usize) -> String {
    let en = crate::i18n::en();
    let units: [&str; 4] = if en {
        ["B", "KB", "MB", "GB"]
    } else {
        ["Б", "КБ", "МБ", "ГБ"]
    };
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < units.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} {}", units[0])
    } else if value < 10.0 {
        let text = format!("{:.1} {}", value, units[unit]);
        if en {
            text
        } else {
            text.replace('.', ",")
        }
    } else {
        format!("{:.0} {}", value, units[unit])
    }
}

/// A float as Studio prints it: up to three decimals, no trailing zeros.
pub fn number(value: f64) -> String {
    if !value.is_finite() {
        return if value.is_nan() {
            "nan".into()
        } else if value > 0.0 {
            "inf".into()
        } else {
            "-inf".into()
        };
    }
    let mut text = format!("{value:.3}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".into();
    }
    text
}

fn f(value: f32) -> String {
    number(f64::from(value))
}

fn color8(color: &Color3Data) -> [u8; 3] {
    let channel = |value: f32| (value.clamp(0.0, 1.0) * 255.0).round() as u8;
    [channel(color.r), channel(color.g), channel(color.b)]
}

fn udim(value: &UDim) -> String {
    format!("{}, {}", f(value.scale), value.offset)
}

/// Roblox's `CFrame:ToOrientation()` (Y, X, Z order), in degrees.
pub fn orientation(cframe: &CFrameData) -> [f64; 3] {
    let m = cframe.rotation.map(f64::from);
    let x = (-m[5]).clamp(-1.0, 1.0).asin();
    let (y, z) = if m[5].abs() < 0.999_999 {
        (m[2].atan2(m[8]), m[3].atan2(m[4]))
    } else {
        ((-m[6]).atan2(m[0]), 0.0)
    };
    [x.to_degrees(), y.to_degrees(), z.to_degrees()]
}

fn cframe(value: &CFrameData) -> String {
    let p = &value.position;
    let [x, y, z] = orientation(value);
    format!(
        "{}, {}, {} · {}°, {}°, {}°",
        f(p.x),
        f(p.y),
        f(p.z),
        number(x),
        number(y),
        number(z)
    )
}

fn name_of(dom: &WeakDom, referent: Ref) -> Option<String> {
    dom.get(referent)
        .map(|instance| instance.name().to_string())
}

/// How `value` reads in the sheet. `value_type` is the property's type in
/// the API dump, which names the enum an `Enum` value belongs to.
pub fn describe(dom: &WeakDom, value: &Variant, value_type: Option<&str>) -> Value {
    match value {
        Variant::String(text) => {
            let mut shown: String = text.chars().take(400).collect();
            if shown.len() < text.len() {
                shown.push('…');
            }
            if shown.is_empty() {
                Value::Text("—".into())
            } else {
                Value::Text(shown)
            }
        }
        Variant::Bool(on) => Value::Bool(*on),
        Variant::Int32(n) => Value::Mono(n.to_string()),
        Variant::Int64(n) => Value::Mono(n.to_string()),
        Variant::Float32(n) => Value::Mono(f(*n)),
        Variant::Float64(n) => Value::Mono(number(*n)),
        Variant::BrickColor(n) => match BrickColor::from_number(*n) {
            Some(color) => Value::Color(color.rgb, color.name.to_string()),
            None => Value::Mono(n.to_string()),
        },
        Variant::Color3(color) => {
            let rgb = color8(color);
            Value::Color(rgb, format!("{}, {}, {}", rgb[0], rgb[1], rgb[2]))
        }
        Variant::Color3uint8 { r, g, b } => Value::Color([*r, *g, *b], format!("{r}, {g}, {b}")),
        Variant::Vector2(v) => Value::Mono(format!("{}, {}", f(v.x), f(v.y))),
        Variant::Vector3(v) => Value::Mono(format!("{}, {}, {}", f(v.x), f(v.y), f(v.z))),
        Variant::Vector3int16 { x, y, z } => Value::Mono(format!("{x}, {y}, {z}")),
        Variant::Ray { origin, direction } => Value::Mono(format!(
            "{}, {}, {} → {}, {}, {}",
            f(origin.x),
            f(origin.y),
            f(origin.z),
            f(direction.x),
            f(direction.y),
            f(direction.z)
        )),
        Variant::Faces(faces) => {
            let names: Vec<&str> = [
                (faces.right, "Right"),
                (faces.top, "Top"),
                (faces.back, "Back"),
                (faces.left, "Left"),
                (faces.bottom, "Bottom"),
                (faces.front, "Front"),
            ]
            .iter()
            .filter(|(on, _)| *on)
            .map(|(_, name)| *name)
            .collect();
            Value::Text(if names.is_empty() {
                "—".into()
            } else {
                names.join(", ")
            })
        }
        Variant::Axes(axes) => {
            let names: Vec<&str> = [(axes.x, "X"), (axes.y, "Y"), (axes.z, "Z")]
                .iter()
                .filter(|(on, _)| *on)
                .map(|(_, name)| *name)
                .collect();
            Value::Text(if names.is_empty() {
                "—".into()
            } else {
                names.join(", ")
            })
        }
        Variant::CFrame(value) => Value::Mono(cframe(value)),
        Variant::OptionalCFrame(value) => match value {
            Some(value) => Value::Mono(cframe(value)),
            None => Value::Text("—".into()),
        },
        Variant::Enum(n) => {
            let name = value_type
                .and_then(|enum_type| ReflectionDatabase::shared().enum_name(enum_type, *n));
            match name {
                Some(name) => Value::Text(name.to_string()),
                None => Value::Mono(n.to_string()),
            }
        }
        Variant::Ref(referent) => match name_of(dom, *referent) {
            Some(name) => Value::Ref(Some(*referent), name),
            None => Value::Ref(None, "—".into()),
        },
        Variant::NumberSequence(sequence) => {
            let points: Vec<String> = sequence
                .keypoints
                .iter()
                .take(6)
                .map(|point| format!("{}:{}", f(point.time), f(point.value)))
                .collect();
            Value::Mono(points.join("  "))
        }
        Variant::ColorSequence(sequence) => match sequence.keypoints.first() {
            Some(first) => {
                let rgb = color8(&first.color);
                let last = sequence
                    .keypoints
                    .last()
                    .map(|point| color8(&point.color))
                    .unwrap_or(rgb);
                Value::Color(
                    rgb,
                    format!(
                        "{} → {} · {}",
                        hex(rgb),
                        hex(last),
                        plural(sequence.keypoints.len(), "точка", "точки", "точек")
                    ),
                )
            }
            None => Value::Text("—".into()),
        },
        Variant::NumberRange(range) => Value::Mono(format!("{} – {}", f(range.min), f(range.max))),
        Variant::Rect(rect) => Value::Mono(format!(
            "{}, {}, {}, {}",
            f(rect.min.x),
            f(rect.min.y),
            f(rect.max.x),
            f(rect.max.y)
        )),
        Variant::PhysicalProperties(properties) => match properties {
            rbx_dom::PhysicalProperties::Default => {
                Value::Text(tr!("По умолчанию", "Default").into())
            }
            rbx_dom::PhysicalProperties::Custom {
                density,
                friction,
                elasticity,
                ..
            } => Value::Mono(format!(
                "ρ {} · μ {} · e {}",
                f(*density),
                f(*friction),
                f(*elasticity)
            )),
        },
        Variant::SharedString(_) => Value::Text(tr!("общие данные", "shared data").into()),
        Variant::UDim(value) => Value::Mono(format!("{{{}}}", udim(value))),
        Variant::UDim2(value) => {
            Value::Mono(format!("{{{}}}, {{{}}}", udim(&value.x), udim(&value.y)))
        }
        Variant::UniqueId(id) => {
            Value::Mono(format!("{:016x}{:08x}{:08x}", id.random, id.time, id.index))
        }
        Variant::Font(font) => {
            let family = font
                .family
                .rsplit('/')
                .next()
                .unwrap_or(&font.family)
                .trim_end_matches(".json");
            Value::Text(format!("{family} · {}", font.weight))
        }
        Variant::SecurityCapabilities(bits) => Value::Mono(format!("0x{bits:x}")),
        Variant::Content(content) => match content {
            Content::None => Value::Text("—".into()),
            Content::Uri(uri) => Value::Text(uri.clone()),
            Content::Object(referent) => match name_of(dom, *referent) {
                Some(name) => Value::Ref(Some(*referent), name),
                None => Value::Ref(None, "—".into()),
            },
        },
        Variant::Unknown { raw, .. } => Value::Text(trf!(
            "двоичные данные, {}",
            "binary data, {}",
            human_bytes(raw.len())
        )),
    }
}

fn hex(rgb: [u8; 3]) -> String {
    format!("#{:02x}{:02x}{:02x}", rgb[0], rgb[1], rgb[2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use rbx_dom::Vector3Data;

    #[test]
    fn numbers_and_plurals() {
        assert_eq!(number(1.0), "1");
        assert_eq!(number(0.5), "0.5");
        assert_eq!(number(-0.0001), "0");
        assert_eq!(number(1.23456), "1.235");
        assert_eq!(plural(1, "строка", "строки", "строк"), "1 строка");
        assert_eq!(plural(3, "строка", "строки", "строк"), "3 строки");
        assert_eq!(plural(11, "строка", "строки", "строк"), "11 строк");
        assert_eq!(plural(21, "строка", "строки", "строк"), "21 строка");
        assert_eq!(group_digits(2418), "2\u{202f}418");
        assert_eq!(human_bytes(512), "512 Б");
        assert_eq!(human_bytes(4_404_019), "4,2 МБ");
        assert_eq!(human_bytes(122_880), "120 КБ");
    }

    #[test]
    fn orientation_matches_roblox() {
        // CFrame.Angles(0, math.rad(90), 0)
        let cframe = CFrameData {
            position: Vector3Data {
                x: 0.0,
                y: 0.0,
                z: 0.0,
            },
            rotation: [0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0],
        };
        let [x, y, z] = orientation(&cframe);
        assert!((x.abs() + (y - 90.0).abs() + z.abs()) < 1e-6);
    }

    #[test]
    fn a_part_sheet_groups_its_properties() {
        let mut dom = WeakDom::new();
        let part = dom.new_instance("Part", "Baseplate", None);
        let instance = dom.get_mut(part).unwrap();
        instance
            .properties_mut()
            .insert("Anchored".into(), Variant::Bool(true));
        instance.properties_mut().insert(
            "Color3uint8".into(),
            Variant::Color3uint8 {
                r: 91,
                g: 154,
                b: 76,
            },
        );
        instance
            .properties_mut()
            .insert("Material".into(), Variant::Enum(512));
        let groups = sheet(&dom, part);
        assert_eq!(groups[0].title, "Данные");
        let all: Vec<&Property> = groups.iter().flat_map(|g| &g.properties).collect();
        let find = |name: &str| all.iter().find(|p| p.name == name).unwrap().value.clone();
        assert_eq!(find("Anchored"), Value::Bool(true));
        assert_eq!(
            find("Color"),
            Value::Color([91, 154, 76], "91, 154, 76".into())
        );
        assert_eq!(find("Material"), Value::Text("Wood".into()));
        // Defaults are listed too, and say how they are edited.
        let all_props: Vec<&Property> = groups.iter().flat_map(|g| &g.properties).collect();
        let transparency = all_props.iter().find(|p| p.name == "Transparency").unwrap();
        assert!(!transparency.stored);
        assert_eq!(transparency.edit, Edit::Float);
        let material = all_props.iter().find(|p| p.name == "Material").unwrap();
        assert_eq!(material.edit, Edit::Enum("Material".into()));
        assert!(material.stored);
        for name in ["Size", "Color", "CFrame"] {
            let property = all_props.iter().find(|p| p.name == name).unwrap();
            assert_ne!(property.edit, Edit::None, "{name}");
        }
        let class_name = all_props.iter().find(|p| p.name == "ClassName").unwrap();
        assert_eq!(class_name.edit, Edit::None);
        // Each canonical name once (Color3uint8 is Color).
        assert_eq!(all_props.iter().filter(|p| p.name == "Color").count(), 1);
        assert!(all_props.iter().all(|p| p.name != "Color3uint8"));
    }

    #[test]
    fn fields_parse_back_to_the_value() {
        let cases = [
            Variant::Vector3(Vector3Data {
                x: 1.5,
                y: -2.0,
                z: 0.3,
            }),
            Variant::UDim2(rbx_dom::UDim2 {
                x: UDim {
                    scale: 0.5,
                    offset: -10,
                },
                y: UDim {
                    scale: 1.0,
                    offset: 4,
                },
            }),
            Variant::NumberRange(rbx_dom::NumberRange { min: 1.0, max: 2.5 }),
        ];
        for value in cases {
            let edit = edit_for(&value, None);
            let back = parse(&edit, &fields(&value)).unwrap();
            assert_eq!(back, value);
        }
        assert_eq!(fields(&Variant::Float32(0.3)), ["0.3"]);
        assert_eq!(parse_number("1,5").unwrap(), 1.5);
        assert_eq!(parse_number("16*4").unwrap(), 64.0);
        assert_eq!(parse_number("-2+5").unwrap(), 3.0);
        assert!(parse_number("abc").is_err());
        assert_eq!(
            parse(&Edit::Color, &["#ff8000".into()]).unwrap(),
            Variant::Color3(Color3Data {
                r: 1.0,
                g: 128.0 / 255.0,
                b: 0.0
            })
        );
        assert!(parse(&Edit::Color, &["300".into(), "0".into(), "0".into()]).is_err());
        assert_eq!(
            parse(&Edit::Content, &["123".into()]).unwrap(),
            Variant::Content(Content::Uri("rbxassetid://123".into()))
        );
        assert!(parse(&Edit::Int, &["1.5".into()]).is_err());
    }

    #[test]
    fn orientation_round_trips() {
        for (x, y, z) in [(0.0, 90.0, 0.0), (30.0, -45.0, 10.0), (-80.0, 170.0, 60.0)] {
            let rotation = from_orientation(x, y, z);
            let cframe = CFrameData {
                position: Vector3Data {
                    x: 0.0,
                    y: 0.0,
                    z: 0.0,
                },
                rotation,
            };
            let [bx, by, bz] = orientation(&cframe);
            assert!(
                (bx - x).abs() < 1e-3 && (by - y).abs() < 1e-3 && (bz - z).abs() < 1e-3,
                "{x} {y} {z} -> {bx} {by} {bz}"
            );
        }
        assert_eq!(
            from_orientation(0.0, 90.0, 0.0),
            [0.0, 0.0, 1.0, 0.0, 1.0, 0.0, -1.0, 0.0, 0.0]
        );
    }
}
