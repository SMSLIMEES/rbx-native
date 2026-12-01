//! What a script can reach: the classes, members and enums of the Roblox
//! API dump (as embedded in `rbx_reflection`), cut down to what ordinary
//! scripts may use, plus Luau's own globals and libraries and the Roblox
//! data types, which the dump does not describe.

use crate::highlight::Dialect;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::OnceLock;

use rbx_reflection::ReflectionDatabase;
use serde::Deserialize;
use serde_json::Value;

/// What a member is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MemberKind {
    Property,
    Function,
    Event,
    Callback,
}

/// A type as the dump names it, enough to follow a chain like
/// `game.Players.LocalPlayer.Character`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TypeRef {
    None,
    /// An Instance class.
    Class(String),
    /// A data type: `Vector3`, `CFrame`, …
    Data(String),
    /// An item of this enum.
    Enum(String),
    /// `string`, `bool`, `int`, `float`, `double`, `int64`, …
    Primitive(String),
    /// Tables, tuples, variants, functions.
    Other(String),
}

impl TypeRef {
    /// A dump type: `{"Category", "Name"}`, or a list of them (a tuple).
    /// An optional type (`Instance?`) reads as the type itself.
    fn from_raw(raw: Option<&Value>) -> TypeRef {
        let Some(Value::Object(raw)) = raw else {
            return match raw {
                Some(Value::Array(_)) => TypeRef::Other("Tuple".into()),
                _ => TypeRef::None,
            };
        };
        let category = raw
            .get("Category")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let name = raw
            .get("Name")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .trim_end_matches('?')
            .to_string();
        match category {
            "Class" => TypeRef::Class(name),
            "DataType" => TypeRef::Data(name),
            "Enum" => TypeRef::Enum(name),
            "Primitive" if name == "null" => TypeRef::None,
            "Primitive" => TypeRef::Primitive(name),
            _ => TypeRef::Other(name),
        }
    }

    /// How the type reads in Luau.
    pub fn label(&self) -> String {
        match self {
            TypeRef::None => String::new(),
            TypeRef::Class(name) | TypeRef::Data(name) | TypeRef::Other(name) => name.clone(),
            TypeRef::Enum(name) => format!("Enum.{name}"),
            TypeRef::Primitive(name) => match name.as_str() {
                "int" | "int64" | "float" | "double" => "number".into(),
                "bool" => "boolean".into(),
                other => other.into(),
            },
        }
    }
}

#[derive(Clone, Debug)]
pub struct Member {
    pub name: String,
    pub kind: MemberKind,
    /// A property's type, a function's return type.
    pub ty: TypeRef,
    /// A function's or event's parameters: name and type.
    pub params: Vec<(String, TypeRef)>,
}

impl Member {
    /// `(name: type, …)`.
    pub fn signature(&self) -> String {
        let params: Vec<String> = self
            .params
            .iter()
            .map(|(name, ty)| {
                let ty = ty.label();
                if ty.is_empty() {
                    name.clone()
                } else {
                    format!("{name}: {ty}")
                }
            })
            .collect();
        format!("({})", params.join(", "))
    }
}

#[derive(Clone, Debug, Default)]
pub struct Class {
    pub superclass: Option<String>,
    pub members: Vec<Member>,
    pub service: bool,
    pub creatable: bool,
    pub deprecated: bool,
}

/// The script-visible API.
#[derive(Debug, Default)]
pub struct Api {
    classes: HashMap<String, Class>,
    enums: BTreeMap<String, Vec<String>>,
    services: Vec<String>,
    creatable: Vec<String>,
    classes_sorted: Vec<String>,
}

// ---- the dump, as far as it is read here --------------------------------

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawDump {
    classes: Vec<RawClass>,
    enums: Vec<RawEnum>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawClass {
    name: String,
    superclass: String,
    #[serde(default)]
    tags: Vec<Value>,
    #[serde(default)]
    members: Vec<RawMember>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawMember {
    member_type: String,
    name: String,
    #[serde(default)]
    tags: Vec<Value>,
    #[serde(default)]
    security: Value,
    value_type: Option<Value>,
    return_type: Option<Value>,
    #[serde(default)]
    parameters: Vec<RawParam>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawParam {
    name: String,
    #[serde(rename = "Type")]
    ty: Option<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawEnum {
    name: String,
    #[serde(default)]
    items: Vec<RawItem>,
    #[serde(default)]
    tags: Vec<Value>,
}

#[derive(Deserialize)]
#[serde(rename_all = "PascalCase")]
struct RawItem {
    name: String,
    #[serde(default)]
    tags: Vec<Value>,
}

fn has_tag(tags: &[Value], tag: &str) -> bool {
    tags.iter().any(|value| value.as_str() == Some(tag))
}

/// Whether a plain script may use the member: readable with no special
/// security, and not hidden, deprecated or unscriptable.
fn scriptable(member: &RawMember) -> bool {
    if ["Deprecated", "Hidden", "NotScriptable"]
        .iter()
        .any(|tag| has_tag(&member.tags, tag))
    {
        return false;
    }
    let security = match &member.security {
        Value::String(level) => level.as_str(),
        Value::Object(levels) => levels.get("Read").and_then(Value::as_str).unwrap_or("None"),
        _ => "None",
    };
    security == "None"
}

impl Api {
    /// Parsed once, from the dump `rbx_reflection` already embeds.
    pub fn shared() -> &'static Api {
        static API: OnceLock<Api> = OnceLock::new();
        API.get_or_init(|| Api::from_dump(ReflectionDatabase::embedded_dump_json()))
    }

    pub fn from_dump(json: &str) -> Api {
        let raw = match serde_json::from_str::<RawDump>(json) {
            Ok(raw) => raw,
            Err(err) => {
                debug_assert!(false, "the API dump did not parse: {err}");
                return Api::default();
            }
        };
        let mut api = Api::default();
        for class in raw.classes {
            let members = class
                .members
                .iter()
                .filter(|member| scriptable(member))
                .filter_map(|member| {
                    let kind = match member.member_type.as_str() {
                        "Property" => MemberKind::Property,
                        "Function" => MemberKind::Function,
                        "Event" => MemberKind::Event,
                        "Callback" => MemberKind::Callback,
                        _ => return None,
                    };
                    let ty = match kind {
                        MemberKind::Property => TypeRef::from_raw(member.value_type.as_ref()),
                        _ => TypeRef::from_raw(member.return_type.as_ref()),
                    };
                    Some(Member {
                        name: member.name.clone(),
                        kind,
                        ty,
                        params: member
                            .parameters
                            .iter()
                            .map(|param| (param.name.clone(), TypeRef::from_raw(param.ty.as_ref())))
                            .collect(),
                    })
                })
                .collect();
            let deprecated = has_tag(&class.tags, "Deprecated");
            let service = has_tag(&class.tags, "Service");
            let creatable = !has_tag(&class.tags, "NotCreatable") && !service && !deprecated;
            if service && !deprecated {
                api.services.push(class.name.clone());
            }
            if creatable {
                api.creatable.push(class.name.clone());
            }
            api.classes.insert(
                class.name,
                Class {
                    superclass: Some(class.superclass).filter(|name| name != "<<<ROOT>>>"),
                    members,
                    service,
                    creatable,
                    deprecated,
                },
            );
        }
        for item in raw.enums {
            if has_tag(&item.tags, "Deprecated") {
                continue;
            }
            let items = item
                .items
                .into_iter()
                .filter(|item| !has_tag(&item.tags, "Deprecated"))
                .map(|item| item.name)
                .collect();
            api.enums.insert(item.name, items);
        }
        api.services.sort();
        api.creatable.sort();
        api.classes_sorted = api
            .classes
            .iter()
            .filter(|(_, class)| !class.deprecated)
            .map(|(name, _)| name.clone())
            .collect();
        api.classes_sorted.sort();
        api
    }

    pub fn class(&self, name: &str) -> Option<&Class> {
        self.classes.get(name)
    }

    pub fn is_class(&self, name: &str) -> bool {
        self.classes.contains_key(name)
    }

    /// Every member `class` has, its own first, then inherited ones (a
    /// name a subclass redefines is listed once).
    pub fn members(&self, class: &str) -> Vec<&Member> {
        let mut out = Vec::new();
        let mut seen = HashSet::new();
        let mut current = Some(class);
        let mut guard = 0;
        while let Some(name) = current {
            let Some(descriptor) = self.classes.get(name) else {
                break;
            };
            for member in &descriptor.members {
                if seen.insert(member.name.as_str()) {
                    out.push(member);
                }
            }
            current = descriptor.superclass.as_deref();
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        out
    }

    /// The member `name` of `class` or its ancestors.
    pub fn member(&self, class: &str, name: &str) -> Option<&Member> {
        let mut current = Some(class);
        let mut guard = 0;
        while let Some(class) = current {
            let descriptor = self.classes.get(class)?;
            if let Some(member) = descriptor.members.iter().find(|member| member.name == name) {
                return Some(member);
            }
            current = descriptor.superclass.as_deref();
            guard += 1;
            if guard > 64 {
                break;
            }
        }
        None
    }

    pub fn services(&self) -> &[String] {
        &self.services
    }

    pub fn is_service(&self, name: &str) -> bool {
        self.classes.get(name).is_some_and(|class| class.service)
    }

    /// Classes `Instance.new` can make.
    pub fn creatable(&self) -> &[String] {
        &self.creatable
    }

    /// All current class names, sorted (for `IsA("…")`).
    pub fn class_names(&self) -> &[String] {
        &self.classes_sorted
    }

    pub fn enum_names(&self) -> impl Iterator<Item = &str> {
        self.enums.keys().map(String::as_str)
    }

    pub fn enum_items(&self, name: &str) -> Option<&[String]> {
        self.enums.get(name).map(Vec::as_slice)
    }
}

// ---- what the dump leaves out --------------------------------------------

pub const KEYWORDS: &[&str] = &[
    "and", "break", "const", "continue", "do", "else", "elseif", "end", "false", "for", "function",
    "if", "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

/// Keywords that are always followed by something on the same line.
pub const KEYWORDS_SPACED: &[&str] = &[
    "and", "const", "elseif", "for", "function", "if", "in", "local", "not", "or", "return",
    "until", "while",
];

/// Global functions: name and a short signature.
pub const GLOBAL_FUNCTIONS: &[(&str, &str)] = &[
    ("print", "(...)"),
    ("warn", "(...)"),
    ("error", "(message, level?)"),
    ("assert", "(value, message?)"),
    ("require", "(module: ModuleScript)"),
    ("pairs", "(t)"),
    ("ipairs", "(t)"),
    ("next", "(t, key?)"),
    ("select", "(index, ...)"),
    ("type", "(value): string"),
    ("typeof", "(value): string"),
    ("tostring", "(value): string"),
    ("tonumber", "(value, base?): number?"),
    ("pcall", "(f, ...)"),
    ("xpcall", "(f, handler, ...)"),
    ("rawget", "(t, key)"),
    ("rawset", "(t, key, value)"),
    ("rawequal", "(a, b)"),
    ("rawlen", "(t)"),
    ("setmetatable", "(t, mt)"),
    ("getmetatable", "(t)"),
    ("unpack", "(t, i?, j?)"),
    ("tick", "(): number"),
    ("time", "(): number"),
    ("elapsedTime", "(): number"),
    ("wait", "(seconds?)"),
    ("delay", "(seconds, f)"),
    ("spawn", "(f)"),
    ("gcinfo", "(): number"),
    ("newproxy", "(mt?)"),
];

/// Global values and the class they are an instance of.
pub const GLOBAL_OBJECTS: &[(&str, &str)] = &[
    ("game", "DataModel"),
    ("workspace", "Workspace"),
    ("Workspace", "Workspace"),
    ("plugin", "Plugin"),
];

pub const GLOBAL_OTHER: &[&str] = &[
    "script", "shared", "_G", "_VERSION", "Enum", "Instance", "self",
];

/// A library's or data type's member: name, `f`unction / `m`ethod /
/// `p`roperty, and the type it gives (empty when it does not matter).
pub type Entry = (&'static str, char, &'static str);

/// Luau libraries: functions (`f`) and constants (`p`), with what a
/// function returns where it matters (`string`, `number`, `table`).
pub const LIBRARIES: &[(&str, &[Entry])] = &[
    (
        "math",
        &[
            ("abs", 'f', "number"),
            ("acos", 'f', "number"),
            ("asin", 'f', "number"),
            ("atan", 'f', "number"),
            ("atan2", 'f', "number"),
            ("ceil", 'f', "number"),
            ("clamp", 'f', "number"),
            ("cos", 'f', "number"),
            ("cosh", 'f', "number"),
            ("deg", 'f', "number"),
            ("exp", 'f', "number"),
            ("floor", 'f', "number"),
            ("fmod", 'f', "number"),
            ("frexp", 'f', ""),
            ("ldexp", 'f', "number"),
            ("lerp", 'f', "number"),
            ("log", 'f', "number"),
            ("log10", 'f', "number"),
            ("map", 'f', "number"),
            ("max", 'f', "number"),
            ("min", 'f', "number"),
            ("modf", 'f', ""),
            ("noise", 'f', "number"),
            ("pow", 'f', "number"),
            ("rad", 'f', "number"),
            ("random", 'f', "number"),
            ("randomseed", 'f', ""),
            ("round", 'f', "number"),
            ("sign", 'f', "number"),
            ("sin", 'f', "number"),
            ("sinh", 'f', "number"),
            ("sqrt", 'f', "number"),
            ("tan", 'f', "number"),
            ("tanh", 'f', "number"),
            ("pi", 'p', "number"),
            ("huge", 'p', "number"),
        ],
    ),
    (
        "string",
        &[
            ("byte", 'f', "number"),
            ("char", 'f', "string"),
            ("find", 'f', ""),
            ("format", 'f', "string"),
            ("gmatch", 'f', ""),
            ("gsub", 'f', "string"),
            ("len", 'f', "number"),
            ("lower", 'f', "string"),
            ("match", 'f', ""),
            ("pack", 'f', "string"),
            ("packsize", 'f', "number"),
            ("rep", 'f', "string"),
            ("reverse", 'f', "string"),
            ("split", 'f', "table"),
            ("sub", 'f', "string"),
            ("unpack", 'f', ""),
            ("upper", 'f', "string"),
        ],
    ),
    (
        "table",
        &[
            ("clear", 'f', ""),
            ("clone", 'f', "table"),
            ("concat", 'f', "string"),
            ("create", 'f', "table"),
            ("find", 'f', ""),
            ("freeze", 'f', "table"),
            ("insert", 'f', ""),
            ("isfrozen", 'f', "boolean"),
            ("maxn", 'f', "number"),
            ("move", 'f', "table"),
            ("pack", 'f', "table"),
            ("remove", 'f', ""),
            ("sort", 'f', ""),
            ("unpack", 'f', ""),
        ],
    ),
    (
        "task",
        &[
            ("wait", 'f', "number"),
            ("spawn", 'f', ""),
            ("defer", 'f', ""),
            ("delay", 'f', ""),
            ("cancel", 'f', ""),
            ("desynchronize", 'f', ""),
            ("synchronize", 'f', ""),
        ],
    ),
    (
        "coroutine",
        &[
            ("close", 'f', ""),
            ("create", 'f', ""),
            ("isyieldable", 'f', "boolean"),
            ("resume", 'f', ""),
            ("running", 'f', ""),
            ("status", 'f', "string"),
            ("wrap", 'f', ""),
            ("yield", 'f', ""),
        ],
    ),
    (
        "os",
        &[
            ("clock", 'f', "number"),
            ("date", 'f', ""),
            ("difftime", 'f', "number"),
            ("time", 'f', "number"),
        ],
    ),
    (
        "bit32",
        &[
            ("arshift", 'f', "number"),
            ("band", 'f', "number"),
            ("bnot", 'f', "number"),
            ("bor", 'f', "number"),
            ("btest", 'f', "boolean"),
            ("bxor", 'f', "number"),
            ("byteswap", 'f', "number"),
            ("countlz", 'f', "number"),
            ("countrz", 'f', "number"),
            ("extract", 'f', "number"),
            ("lrotate", 'f', "number"),
            ("lshift", 'f', "number"),
            ("replace", 'f', "number"),
            ("rrotate", 'f', "number"),
            ("rshift", 'f', "number"),
        ],
    ),
    (
        "utf8",
        &[
            ("char", 'f', "string"),
            ("charpattern", 'p', "string"),
            ("codepoint", 'f', ""),
            ("codes", 'f', ""),
            ("len", 'f', ""),
            ("offset", 'f', "number"),
        ],
    ),
    (
        "debug",
        &[
            ("info", 'f', ""),
            ("traceback", 'f', "string"),
            ("profilebegin", 'f', ""),
            ("profileend", 'f', ""),
            ("setmemorycategory", 'f', ""),
            ("resetmemorycategory", 'f', ""),
        ],
    ),
    (
        "buffer",
        &[
            ("create", 'f', "buffer"),
            ("fromstring", 'f', "buffer"),
            ("tostring", 'f', "string"),
            ("len", 'f', "number"),
            ("copy", 'f', ""),
            ("fill", 'f', ""),
            ("readi8", 'f', "number"),
            ("readu8", 'f', "number"),
            ("readi16", 'f', "number"),
            ("readu16", 'f', "number"),
            ("readi32", 'f', "number"),
            ("readu32", 'f', "number"),
            ("readf32", 'f', "number"),
            ("readf64", 'f', "number"),
            ("writei8", 'f', ""),
            ("writeu8", 'f', ""),
            ("writei16", 'f', ""),
            ("writeu16", 'f', ""),
            ("writei32", 'f', ""),
            ("writeu32", 'f', ""),
            ("writef32", 'f', ""),
            ("writef64", 'f', ""),
            ("readstring", 'f', "string"),
            ("writestring", 'f', ""),
        ],
    ),
];

/// A data type: its constructors and constants (on the global table) and
/// its fields (`p`) and methods (`m`), each with the type it gives.
pub struct DataType {
    pub name: &'static str,
    pub statics: &'static [Entry],
    pub members: &'static [Entry],
}

const V3: &str = "Vector3";
const CF: &str = "CFrame";

pub const DATA_TYPES: &[DataType] = &[
    DataType {
        name: "Vector3",
        statics: &[
            ("new", 'f', V3),
            ("zero", 'p', V3),
            ("one", 'p', V3),
            ("xAxis", 'p', V3),
            ("yAxis", 'p', V3),
            ("zAxis", 'p', V3),
            ("fromNormalId", 'f', V3),
            ("fromAxis", 'f', V3),
        ],
        members: &[
            ("X", 'p', "number"),
            ("Y", 'p', "number"),
            ("Z", 'p', "number"),
            ("Magnitude", 'p', "number"),
            ("Unit", 'p', V3),
            ("Abs", 'm', V3),
            ("Ceil", 'm', V3),
            ("Floor", 'm', V3),
            ("Sign", 'm', V3),
            ("Cross", 'm', V3),
            ("Angle", 'm', "number"),
            ("Dot", 'm', "number"),
            ("FuzzyEq", 'm', "boolean"),
            ("Lerp", 'm', V3),
            ("Max", 'm', V3),
            ("Min", 'm', V3),
        ],
    },
    DataType {
        name: "Vector2",
        statics: &[
            ("new", 'f', "Vector2"),
            ("zero", 'p', "Vector2"),
            ("one", 'p', "Vector2"),
            ("xAxis", 'p', "Vector2"),
            ("yAxis", 'p', "Vector2"),
        ],
        members: &[
            ("X", 'p', "number"),
            ("Y", 'p', "number"),
            ("Magnitude", 'p', "number"),
            ("Unit", 'p', "Vector2"),
            ("Abs", 'm', "Vector2"),
            ("Ceil", 'm', "Vector2"),
            ("Floor", 'm', "Vector2"),
            ("Sign", 'm', "Vector2"),
            ("Cross", 'm', "number"),
            ("Angle", 'm', "number"),
            ("Dot", 'm', "number"),
            ("FuzzyEq", 'm', "boolean"),
            ("Lerp", 'm', "Vector2"),
            ("Max", 'm', "Vector2"),
            ("Min", 'm', "Vector2"),
        ],
    },
    DataType {
        name: "CFrame",
        statics: &[
            ("new", 'f', CF),
            ("lookAt", 'f', CF),
            ("lookAlong", 'f', CF),
            ("Angles", 'f', CF),
            ("fromEulerAnglesXYZ", 'f', CF),
            ("fromEulerAnglesYXZ", 'f', CF),
            ("fromOrientation", 'f', CF),
            ("fromAxisAngle", 'f', CF),
            ("fromMatrix", 'f', CF),
            ("identity", 'p', CF),
        ],
        members: &[
            ("Position", 'p', V3),
            ("Rotation", 'p', CF),
            ("X", 'p', "number"),
            ("Y", 'p', "number"),
            ("Z", 'p', "number"),
            ("LookVector", 'p', V3),
            ("RightVector", 'p', V3),
            ("UpVector", 'p', V3),
            ("XVector", 'p', V3),
            ("YVector", 'p', V3),
            ("ZVector", 'p', V3),
            ("Inverse", 'm', CF),
            ("Lerp", 'm', CF),
            ("Orthonormalize", 'm', CF),
            ("ToWorldSpace", 'm', CF),
            ("ToObjectSpace", 'm', CF),
            ("PointToWorldSpace", 'm', V3),
            ("PointToObjectSpace", 'm', V3),
            ("VectorToWorldSpace", 'm', V3),
            ("VectorToObjectSpace", 'm', V3),
            ("GetComponents", 'm', ""),
            ("ToEulerAnglesXYZ", 'm', ""),
            ("ToEulerAnglesYXZ", 'm', ""),
            ("ToOrientation", 'm', ""),
            ("ToAxisAngle", 'm', ""),
            ("FuzzyEq", 'm', "boolean"),
        ],
    },
    DataType {
        name: "Color3",
        statics: &[
            ("new", 'f', "Color3"),
            ("fromRGB", 'f', "Color3"),
            ("fromHSV", 'f', "Color3"),
            ("fromHex", 'f', "Color3"),
        ],
        members: &[
            ("R", 'p', "number"),
            ("G", 'p', "number"),
            ("B", 'p', "number"),
            ("Lerp", 'm', "Color3"),
            ("ToHSV", 'm', ""),
            ("ToHex", 'm', "string"),
        ],
    },
    DataType {
        name: "UDim2",
        statics: &[
            ("new", 'f', "UDim2"),
            ("fromScale", 'f', "UDim2"),
            ("fromOffset", 'f', "UDim2"),
        ],
        members: &[
            ("X", 'p', "UDim"),
            ("Y", 'p', "UDim"),
            ("Width", 'p', "UDim"),
            ("Height", 'p', "UDim"),
            ("Lerp", 'm', "UDim2"),
        ],
    },
    DataType {
        name: "UDim",
        statics: &[("new", 'f', "UDim")],
        members: &[("Scale", 'p', "number"), ("Offset", 'p', "number")],
    },
    DataType {
        name: "BrickColor",
        statics: &[
            ("new", 'f', "BrickColor"),
            ("random", 'f', "BrickColor"),
            ("palette", 'f', "BrickColor"),
            ("White", 'f', "BrickColor"),
            ("Black", 'f', "BrickColor"),
            ("Red", 'f', "BrickColor"),
            ("Green", 'f', "BrickColor"),
            ("Blue", 'f', "BrickColor"),
            ("Yellow", 'f', "BrickColor"),
            ("Gray", 'f', "BrickColor"),
            ("DarkGray", 'f', "BrickColor"),
        ],
        members: &[
            ("Name", 'p', "string"),
            ("Number", 'p', "number"),
            ("Color", 'p', "Color3"),
            ("r", 'p', "number"),
            ("g", 'p', "number"),
            ("b", 'p', "number"),
        ],
    },
    DataType {
        name: "TweenInfo",
        statics: &[("new", 'f', "TweenInfo")],
        members: &[
            ("Time", 'p', "number"),
            ("EasingStyle", 'p', ""),
            ("EasingDirection", 'p', ""),
            ("RepeatCount", 'p', "number"),
            ("Reverses", 'p', "boolean"),
            ("DelayTime", 'p', "number"),
        ],
    },
    DataType {
        name: "Random",
        statics: &[("new", 'f', "Random")],
        members: &[
            ("NextInteger", 'm', "number"),
            ("NextNumber", 'm', "number"),
            ("NextUnitVector", 'm', V3),
            ("Shuffle", 'm', ""),
            ("Clone", 'm', "Random"),
        ],
    },
    DataType {
        name: "Ray",
        statics: &[("new", 'f', "Ray")],
        members: &[
            ("Origin", 'p', V3),
            ("Direction", 'p', V3),
            ("Unit", 'p', "Ray"),
            ("ClosestPoint", 'm', V3),
            ("Distance", 'm', "number"),
        ],
    },
    DataType {
        name: "RaycastParams",
        statics: &[("new", 'f', "RaycastParams")],
        members: &[
            ("FilterDescendantsInstances", 'p', ""),
            ("FilterType", 'p', ""),
            ("IgnoreWater", 'p', "boolean"),
            ("CollisionGroup", 'p', "string"),
            ("RespectCanCollide", 'p', "boolean"),
            ("BruteForceAllSlow", 'p', "boolean"),
            ("AddToFilter", 'm', ""),
        ],
    },
    DataType {
        name: "OverlapParams",
        statics: &[("new", 'f', "OverlapParams")],
        members: &[
            ("FilterDescendantsInstances", 'p', ""),
            ("FilterType", 'p', ""),
            ("MaxParts", 'p', "number"),
            ("CollisionGroup", 'p', "string"),
            ("RespectCanCollide", 'p', "boolean"),
            ("BruteForceAllSlow", 'p', "boolean"),
            ("AddToFilter", 'm', ""),
        ],
    },
    DataType {
        name: "RaycastResult",
        statics: &[],
        members: &[
            ("Instance", 'p', "BasePart"),
            ("Position", 'p', V3),
            ("Normal", 'p', V3),
            ("Distance", 'p', "number"),
            ("Material", 'p', ""),
        ],
    },
    DataType {
        name: "NumberRange",
        statics: &[("new", 'f', "NumberRange")],
        members: &[("Min", 'p', "number"), ("Max", 'p', "number")],
    },
    DataType {
        name: "NumberSequence",
        statics: &[("new", 'f', "NumberSequence")],
        members: &[("Keypoints", 'p', "")],
    },
    DataType {
        name: "ColorSequence",
        statics: &[("new", 'f', "ColorSequence")],
        members: &[("Keypoints", 'p', "")],
    },
    DataType {
        name: "NumberSequenceKeypoint",
        statics: &[("new", 'f', "NumberSequenceKeypoint")],
        members: &[
            ("Time", 'p', "number"),
            ("Value", 'p', "number"),
            ("Envelope", 'p', "number"),
        ],
    },
    DataType {
        name: "ColorSequenceKeypoint",
        statics: &[("new", 'f', "ColorSequenceKeypoint")],
        members: &[("Time", 'p', "number"), ("Value", 'p', "Color3")],
    },
    DataType {
        name: "Rect",
        statics: &[("new", 'f', "Rect")],
        members: &[
            ("Min", 'p', "Vector2"),
            ("Max", 'p', "Vector2"),
            ("Width", 'p', "number"),
            ("Height", 'p', "number"),
        ],
    },
    DataType {
        name: "Region3",
        statics: &[("new", 'f', "Region3")],
        members: &[
            ("CFrame", 'p', CF),
            ("Size", 'p', V3),
            ("ExpandToGrid", 'm', "Region3"),
        ],
    },
    DataType {
        name: "PhysicalProperties",
        statics: &[("new", 'f', "PhysicalProperties")],
        members: &[
            ("Density", 'p', "number"),
            ("Friction", 'p', "number"),
            ("Elasticity", 'p', "number"),
            ("FrictionWeight", 'p', "number"),
            ("ElasticityWeight", 'p', "number"),
        ],
    },
    DataType {
        name: "DateTime",
        statics: &[
            ("now", 'f', "DateTime"),
            ("fromUnixTimestamp", 'f', "DateTime"),
            ("fromUnixTimestampMillis", 'f', "DateTime"),
            ("fromUniversalTime", 'f', "DateTime"),
            ("fromLocalTime", 'f', "DateTime"),
            ("fromIsoDate", 'f', "DateTime"),
        ],
        members: &[
            ("UnixTimestamp", 'p', "number"),
            ("UnixTimestampMillis", 'p', "number"),
            ("ToUniversalTime", 'm', ""),
            ("ToLocalTime", 'm', ""),
            ("ToIsoDate", 'm', "string"),
            ("FormatUniversalTime", 'm', "string"),
            ("FormatLocalTime", 'm', "string"),
        ],
    },
    DataType {
        name: "Font",
        statics: &[
            ("new", 'f', "Font"),
            ("fromEnum", 'f', "Font"),
            ("fromName", 'f', "Font"),
            ("fromId", 'f', "Font"),
        ],
        members: &[
            ("Family", 'p', "string"),
            ("Weight", 'p', ""),
            ("Style", 'p', ""),
            ("Bold", 'p', "boolean"),
        ],
    },
    DataType {
        name: "RBXScriptSignal",
        statics: &[],
        members: &[
            ("Connect", 'm', "RBXScriptConnection"),
            ("Once", 'm', "RBXScriptConnection"),
            ("ConnectParallel", 'm', "RBXScriptConnection"),
            ("Wait", 'm', ""),
        ],
    },
    DataType {
        name: "RBXScriptConnection",
        statics: &[],
        members: &[("Connected", 'p', "boolean"), ("Disconnect", 'm', "")],
    },
    DataType {
        name: "EnumItem",
        statics: &[],
        members: &[
            ("Name", 'p', "string"),
            ("Value", 'p', "number"),
            ("EnumType", 'p', ""),
        ],
    },
    DataType {
        name: "string",
        statics: &[],
        members: &[
            ("byte", 'm', "number"),
            ("find", 'm', ""),
            ("format", 'm', "string"),
            ("gmatch", 'm', ""),
            ("gsub", 'm', "string"),
            ("len", 'm', "number"),
            ("lower", 'm', "string"),
            ("match", 'm', ""),
            ("rep", 'm', "string"),
            ("reverse", 'm', "string"),
            ("split", 'm', ""),
            ("sub", 'm', "string"),
            ("upper", 'm', "string"),
        ],
    },
];

pub fn data_type(name: &str) -> Option<&'static DataType> {
    DATA_TYPES.iter().find(|data| data.name == name)
}

/// The libraries of the dialect scripts are read as.
pub fn libraries() -> &'static [(&'static str, &'static [Entry])] {
    match crate::highlight::dialect() {
        Dialect::Luau => LIBRARIES,
        Dialect::Lua55 => LUA_LIBRARIES,
    }
}

pub fn library(name: &str) -> Option<&'static [Entry]> {
    libraries()
        .iter()
        .find(|(library, _)| *library == name)
        .map(|(_, members)| *members)
}

/// Lua 5.5's keywords (`global` declares globals; `goto` jumps to a
/// `::label::`).
pub const LUA_KEYWORDS: &[&str] = &[
    "and", "break", "do", "else", "elseif", "end", "false", "for", "function", "global", "goto",
    "if", "in", "local", "nil", "not", "or", "repeat", "return", "then", "true", "until", "while",
];

pub const LUA_KEYWORDS_SPACED: &[&str] = &[
    "and", "elseif", "for", "function", "global", "goto", "if", "in", "local", "not", "or",
    "return", "until", "while",
];

/// Lua 5.5's basic functions (manual §6.2).
pub const LUA_GLOBAL_FUNCTIONS: &[(&str, &str)] = &[
    ("print", "(...)"),
    ("warn", "(msg, ...)"),
    ("error", "(message, level?)"),
    ("assert", "(v, message?)"),
    ("require", "(modname): any"),
    ("pairs", "(t)"),
    ("ipairs", "(t)"),
    ("next", "(t, key?)"),
    ("select", "(index, ...)"),
    ("type", "(v): string"),
    ("tostring", "(v): string"),
    ("tonumber", "(e, base?): number"),
    ("pcall", "(f, ...): boolean, ..."),
    ("xpcall", "(f, msgh, ...): boolean, ..."),
    ("getmetatable", "(object)"),
    ("setmetatable", "(t, mt): table"),
    ("rawequal", "(v1, v2): boolean"),
    ("rawget", "(t, k)"),
    ("rawset", "(t, k, v): table"),
    ("rawlen", "(v): integer"),
    ("collectgarbage", "(opt?, ...)"),
    ("load", "(chunk, chunkname?, mode?, env?)"),
    ("loadfile", "(filename?, mode?, env?)"),
    ("dofile", "(filename?)"),
];

pub const LUA_GLOBAL_OTHER: &[&str] = &["_G", "_VERSION", "self", "arg"];

/// Lua 5.5's standard libraries (manual §6.2–6.10).
pub const LUA_LIBRARIES: &[(&str, &[Entry])] = &[
    (
        "coroutine",
        &[
            ("close", 'f', ""),
            ("create", 'f', ""),
            ("isyieldable", 'f', ""),
            ("resume", 'f', ""),
            ("running", 'f', ""),
            ("status", 'f', "string"),
            ("wrap", 'f', ""),
            ("yield", 'f', ""),
        ],
    ),
    (
        "debug",
        &[
            ("debug", 'f', ""),
            ("gethook", 'f', ""),
            ("getinfo", 'f', "table"),
            ("getlocal", 'f', ""),
            ("getmetatable", 'f', ""),
            ("getregistry", 'f', "table"),
            ("getupvalue", 'f', ""),
            ("getuservalue", 'f', ""),
            ("sethook", 'f', ""),
            ("setlocal", 'f', ""),
            ("setmetatable", 'f', ""),
            ("setupvalue", 'f', ""),
            ("setuservalue", 'f', ""),
            ("traceback", 'f', "string"),
            ("upvalueid", 'f', ""),
            ("upvaluejoin", 'f', ""),
        ],
    ),
    (
        "io",
        &[
            ("close", 'f', ""),
            ("flush", 'f', ""),
            ("input", 'f', ""),
            ("lines", 'f', ""),
            ("open", 'f', ""),
            ("output", 'f', ""),
            ("popen", 'f', ""),
            ("read", 'f', ""),
            ("stderr", 'p', ""),
            ("stdin", 'p', ""),
            ("stdout", 'p', ""),
            ("tmpfile", 'f', ""),
            ("type", 'f', "string"),
            ("write", 'f', ""),
        ],
    ),
    (
        "math",
        &[
            ("abs", 'f', "number"),
            ("ceil", 'f', "number"),
            ("cos", 'f', "number"),
            ("deg", 'f', "number"),
            ("exp", 'f', "number"),
            ("floor", 'f', "number"),
            ("fmod", 'f', "number"),
            ("frexp", 'f', "number"),
            ("huge", 'p', "number"),
            ("ldexp", 'f', "number"),
            ("log", 'f', "number"),
            ("max", 'f', "number"),
            ("maxinteger", 'p', "number"),
            ("min", 'f', "number"),
            ("mininteger", 'p', "number"),
            ("modf", 'f', "number"),
            ("pi", 'p', "number"),
            ("rad", 'f', "number"),
            ("random", 'f', "number"),
            ("randomseed", 'f', ""),
            ("sin", 'f', "number"),
            ("sqrt", 'f', "number"),
            ("tan", 'f', "number"),
            ("acos", 'f', "number"),
            ("asin", 'f', "number"),
            ("atan", 'f', "number"),
            ("tointeger", 'f', "number"),
            ("type", 'f', "string"),
            ("ult", 'f', ""),
        ],
    ),
    (
        "os",
        &[
            ("clock", 'f', "number"),
            ("date", 'f', ""),
            ("difftime", 'f', "number"),
            ("execute", 'f', ""),
            ("exit", 'f', ""),
            ("getenv", 'f', "string"),
            ("remove", 'f', ""),
            ("rename", 'f', ""),
            ("setlocale", 'f', "string"),
            ("time", 'f', "number"),
            ("tmpname", 'f', "string"),
        ],
    ),
    (
        "package",
        &[
            ("config", 'p', "string"),
            ("cpath", 'p', "string"),
            ("loaded", 'p', "table"),
            ("loadlib", 'f', ""),
            ("path", 'p', "string"),
            ("preload", 'p', "table"),
            ("searchers", 'p', "table"),
            ("searchpath", 'f', ""),
        ],
    ),
    (
        "string",
        &[
            ("byte", 'f', "number"),
            ("char", 'f', "string"),
            ("dump", 'f', "string"),
            ("find", 'f', "number"),
            ("format", 'f', "string"),
            ("gmatch", 'f', ""),
            ("gsub", 'f', "string"),
            ("len", 'f', "number"),
            ("lower", 'f', "string"),
            ("match", 'f', "string"),
            ("pack", 'f', "string"),
            ("packsize", 'f', "number"),
            ("rep", 'f', "string"),
            ("reverse", 'f', "string"),
            ("sub", 'f', "string"),
            ("unpack", 'f', ""),
            ("upper", 'f', "string"),
        ],
    ),
    (
        "table",
        &[
            ("concat", 'f', "string"),
            ("create", 'f', "table"),
            ("insert", 'f', ""),
            ("move", 'f', "table"),
            ("pack", 'f', "table"),
            ("remove", 'f', ""),
            ("sort", 'f', ""),
            ("unpack", 'f', ""),
        ],
    ),
    (
        "utf8",
        &[
            ("char", 'f', "string"),
            ("charpattern", 'p', "string"),
            ("codepoint", 'f', "number"),
            ("codes", 'f', ""),
            ("len", 'f', "number"),
            ("offset", 'f', "number"),
        ],
    ),
];
