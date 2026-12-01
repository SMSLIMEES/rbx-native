use super::*;

/// Completes at the `|` in `source`.
fn at(source: &str) -> Option<Completion> {
    let caret = source.find('|').expect("a caret");
    let text = source.replacen('|', "", 1);
    complete(&text, caret, "Script", Api::shared())
}

fn labels(source: &str) -> Vec<String> {
    at(source).map_or_else(Vec::new, |completion| {
        completion
            .items
            .into_iter()
            .map(|item| item.label)
            .collect()
    })
}

fn has(source: &str, label: &str) -> bool {
    labels(source).iter().any(|item| item == label)
}

#[test]
fn the_dump_loads() {
    let api = Api::shared();
    assert!(api.is_class("Part") && api.is_service("Players"));
    assert!(api
        .services()
        .iter()
        .any(|name| name == "ReplicatedStorage"));
    assert!(api.creatable().iter().any(|name| name == "Part"));
    assert!(!api.creatable().iter().any(|name| name == "Players"));
    let kick = api.member("Player", "Kick").expect("Player:Kick");
    assert_eq!(kick.kind, MemberKind::Function);
    // Inherited, and only what scripts may touch.
    assert!(api.member("Part", "FindFirstChild").is_some());
    assert!(api
        .enum_items("Material")
        .unwrap()
        .iter()
        .any(|item| item == "Plastic"));
}

#[test]
fn services_and_classes_in_strings() {
    assert_eq!(labels(r#"game:GetService("Play|")"#)[0], "Players");
    let completion = at(r#"game:GetService("ReplicatedS|"#).unwrap();
    let first = &completion.items[0];
    assert_eq!(first.label, "ReplicatedStorage");
    // The string was left open: close it.
    assert_eq!(first.insert, "ReplicatedStorage\"");
    assert_eq!(
        at(r#"game:GetService("ReplicatedS|")"#).unwrap().items[0].insert,
        "ReplicatedStorage"
    );
    assert!(has(r#"local p = Instance.new("Pa|")"#, "Part"));
    assert!(!has(r#"Instance.new("Playe|")"#, "Players"));
    assert!(has(r#"if x:IsA("Base|") then"#, "BasePart"));
    // Any other string: nothing.
    assert!(at(r#"print("Pla|")"#).is_none());
}

#[test]
fn members_follow_the_chain() {
    assert!(has("game:|", "GetService"));
    assert!(has("game.|", "Players"));
    assert!(has("workspace:Raycast|", "Raycast") || has("workspace:Ray|", "Raycast"));
    let players = r#"game:GetService("Players")."#;
    assert!(has(&format!("{players}|"), "LocalPlayer"));
    assert!(has(&format!("{players}Pl|"), "PlayerAdded"));
    assert!(has(&format!("{players}LocalPlayer.|"), "Character"));
    assert!(has(&format!("{players}LocalPlayer:|"), "Kick"));
    // `.` lists properties and events, `:` methods.
    assert!(!has(&format!("{players}LocalPlayer.|"), "Kick"));
    assert!(!has(&format!("{players}LocalPlayer:|"), "Character"));
    assert!(has(
        r#"workspace.Model:FindFirstChildOfClass("Humanoid").|"#,
        "WalkSpeed"
    ));
    assert!(has("script.Parent:|", "FindFirstChild"));
    assert!(has("script.|", "Disabled") || has("script.|", "Enabled"));
}

#[test]
fn locals_annotations_and_handlers() {
    let source = r#"local Players = game:GetService("Players")
local RunService = game:GetService("RunService")

Players.PlayerAdded:Connect(function(player)
	player.CharacterAdded:Connect(function(character)
		local humanoid = character:WaitForChild("Humanoid")
		player.|
	end)
end)
"#;
    assert!(has(source, "UserId"));
    assert!(has(
        &source.replace("player.|", "RunService.|"),
        "Heartbeat"
    ));
    assert!(has(
        &source.replace("player.|", "humanoid:|"),
        "FindFirstChild"
    ));
    assert!(has(&source.replace("player.|", "Players:|"), "GetPlayers"));

    let typed = "local function hit(part: BasePart)\n\tpart.|\nend";
    assert!(has(typed, "Anchored"));

    let touched = "script.Parent.Touched:Connect(function(other)\n\tother.|\nend)";
    assert!(has(touched, "CanCollide"));

    let looped = "for _, child in workspace:GetChildren() do\n\tchild.|\nend";
    assert!(has(looped, "Name"));
    let players = "for _, p in ipairs(game.Players:GetPlayers()) do\n\tp.|\nend";
    assert!(has(players, "UserId"));

    let made = "local part = Instance.new(\"Part\")\npart.|";
    assert!(has(made, "Anchored"));
}

#[test]
fn a_method_call_is_not_an_annotation() {
    // `player:Kick()` must not make `player` look declared as a type.
    let source = "local Players = game:GetService(\"Players\")\nlocal player = Players.LocalPlayer\nplayer:Kick()\nplayer.|";
    assert!(has(source, "UserId"));
    let call = "local part = Instance.new(\"Part\")\nprint(part)\npart.|";
    assert!(has(call, "Anchored"));
}

#[test]
fn data_types_enums_libraries() {
    assert!(has("Vector3.|", "new"));
    assert!(has("local v = Vector3.new(1, 2, 3)\nv.|", "Magnitude"));
    assert!(has("local v = Vector3.new(1, 2, 3)\nv:|", "Dot"));
    assert!(has("Instance.new(\"Part\").CFrame.|", "LookVector"));
    assert!(has(
        "local part: BasePart\npart.CFrame.LookVector.|",
        "Unit"
    ));
    assert!(has("local cf = CFrame.new()\ncf:|", "ToWorldSpace"));
    assert!(has("Color3.|", "fromRGB"));
    assert!(has("Enum.|", "Material"));
    assert!(has("Enum.Material.|", "Plastic"));
    assert!(has("Enum.KeyCode.|", "Space"));
    assert!(has("math.|", "clamp"));
    assert!(has("task.|", "wait"));
    assert!(has("string.|", "format"));
    assert!(has("local name = \"x\"\nname:|", "upper"));
    assert!(has("workspace.Name:|", "split"));
    assert!(has("workspace.Part.Touched:|", "Connect"));
    let connection = "local c = workspace.Part.Touched:Connect(f)\nc:|";
    assert!(has(connection, "Disconnect"));
}

#[test]
fn plain_names() {
    assert_eq!(labels("loc|")[0], "local");
    assert!(has("fu|", "function"));
    assert!(has("pri|", "print"));
    assert!(has("wor|", "workspace"));
    assert!(has("Vec|", "Vector3"));
    // The script's own names, but not the half-typed word itself.
    let source = "local humanoidRootPart = nil\nhum|";
    let items = labels(source);
    assert!(items.contains(&"humanoidRootPart".to_string()));
    assert!(!items.contains(&"hum".to_string()));
    // Nothing for an empty word, a number, a comment or a long string.
    assert!(at("local x = |").is_none());
    assert!(at("local x = 1|").is_none());
    assert!(at("-- pri|").is_none());
    assert!(at("--[[\npri|\n]]").is_none());
    assert!(at("local s = [[\npri|").is_none());
    // `..` is concatenation, not a member.
    assert!(at("local s = a ..|").is_none());
}

#[test]
fn inserts() {
    let completion = at("game:GetSer|").unwrap();
    let item = &completion.items[0];
    assert_eq!(item.label, "GetService");
    assert_eq!((item.insert.as_str(), item.back), ("GetService()", 1));
    assert_eq!((completion.start, completion.end), (5, 11));
    // A method with no parameters: the caret goes after the `()`.
    let children = at("workspace:GetChildr|").unwrap();
    assert_eq!(
        (children.items[0].insert.as_str(), children.items[0].back),
        ("GetChildren()", 0)
    );
    // Mid-word: the whole word is replaced.
    let middle = at("game:GetSer|vice").unwrap();
    assert_eq!(middle.end, 15);
    assert_eq!(at("loc|").unwrap().items[0].insert, "local ");
    assert_eq!(at("whi|").unwrap().items[0].insert, "while ");
    assert_eq!(at("en|").unwrap().items[0].insert, "end");
}

#[test]
fn ranking() {
    // Same-case prefix before any-case, shorter before longer.
    let items = labels("game:Get|");
    let position = |name: &str| items.iter().position(|item| item == name).unwrap();
    assert!(position("GetService") < position("GetPropertyChangedSignal"));
    // A word inside the name still matches, after the prefixes.
    assert!(has("game:Service|", "GetService"));
    // After a dot, the property before same-prefix events.
    let player = "local player = game:GetService(\"Players\").LocalPlayer\nplayer.Ch|";
    assert_eq!(labels(player)[0], "Character");
}

/// A small place: Workspace with a model holding a script, and
/// ReplicatedStorage with a remote.
fn world() -> (WeakDom, Ref) {
    let mut dom = WeakDom::new();
    let workspace = dom.new_instance("Workspace", "Workspace", None);
    let car = dom.new_instance("Model", "Car", Some(workspace));
    dom.new_instance("Part", "Body", Some(car));
    dom.new_instance("Seat", "Driver Seat", Some(car));
    dom.new_instance("Part", "end", Some(car));
    let script = dom.new_instance("Script", "Drive", Some(car));
    let storage = dom.new_instance("ReplicatedStorage", "ReplicatedStorage", None);
    dom.new_instance("RemoteEvent", "Honk", Some(storage));
    (dom, script)
}

fn world_labels(source: &str) -> Vec<(String, String)> {
    let (dom, script) = world();
    let caret = source.find('|').expect("a caret");
    let text = source.replacen('|', "", 1);
    let world = World {
        dom: &dom,
        script: Some(script),
    };
    complete_in(&text, caret, "Script", Api::shared(), Some(world)).map_or_else(Vec::new, |c| {
        c.items
            .into_iter()
            .map(|item| (item.label, item.detail))
            .collect()
    })
}

fn world_has(source: &str, label: &str) -> bool {
    world_labels(source).iter().any(|(item, _)| item == label)
}

#[test]
fn objects_of_the_place() {
    // Children by name, with their class.
    let items = world_labels("workspace.|");
    assert_eq!(items[0], ("Car".into(), "Model".into()), "objects first");
    assert!(items.contains(&("Car".into(), "Model".into())), "{items:?}");
    assert!(world_has("workspace.Car.|", "Body"));
    assert!(world_has("game.Workspace.Car.|", "Drive"));
    // Names that are not identifiers (or are keywords) are left out.
    assert!(!world_has("workspace.Car.|", "Driver Seat"));
    assert!(!world_has("workspace.Car.|", "end"));
    // ...but offered in strings.
    assert!(world_has("workspace.Car:WaitForChild(\"|", "Driver Seat"));
    // A child's members are its class's.
    assert!(world_has("workspace.Car.Body.|", "Anchored"));
    assert!(world_has("workspace.Car.Body:|", "GetMass"));
    // The script's own place.
    assert!(world_has("script.Parent.|", "Body"));
    assert!(world_has("script.Parent:|", "GetPivot"));
    assert!(world_has("script.Parent.Parent.|", "Car"));
    assert!(world_has("local car = script.Parent\ncar.|", "Body"));
    // Services, whichever way they are reached.
    assert!(world_has("game.ReplicatedStorage.|", "Honk"));
    assert!(world_has(
        "game:GetService(\"ReplicatedStorage\").|",
        "Honk"
    ));
    assert!(world_has(
        "local rs = game:GetService(\"ReplicatedStorage\")\nrs.Honk:|",
        "FireAllClients"
    ));
    assert!(world_has(
        "workspace:WaitForChild(\"Car\"):FindFirstChild(\"Body\").|",
        "Size"
    ));
    assert!(world_has("workspace.Car[\"Driver Seat\"].|", "Occupant"));
    // `game.` still lists every service, and members still come first.
    assert!(world_has("game.|", "Players"));
    // Unknown children fall back to Instance members.
    assert!(world_has("workspace.Nope.|", "Parent"));
}

#[test]
fn the_word_index_follows_every_line() {
    // Typing on one line reuses the index of the others ...
    assert!(has("local alpha = 1\nlocal beta = 2\nal|", "alpha"));
    assert!(has("local alpha = 1\nlocal beta = 2\nalp|", "alpha"));
    // ... and drops it when another line changes.
    assert!(!has("local gamma = 1\nlocal beta = 2\nal|", "alpha"));
    assert!(has("local gamma = 1\nlocal beta = 2\nga|", "gamma"));
    // Lines after the caret, and what the caret's line does to them.
    assert!(has("be|\nlocal beta = 2", "beta"));
    assert!(!has("--[[ be|\nlocal beta = 2\n]]", "beta"));
    // Names in a long comment are not names.
    assert!(!has(
        "--[[\nlocal hidden = 1\n]]\nlocal shown = 1\nhi|",
        "hidden"
    ));
    assert!(has(
        "--[[\nlocal hidden = 1\n]]\nlocal shown = 1\nsh|",
        "shown"
    ));
    // The word being typed is not suggested to itself, but the same name
    // elsewhere is.
    assert!(!has("local x = 1\nzeta|", "zeta"));
    assert!(has("local zeta = 1\nzet|", "zeta"));
}

#[test]
fn the_editor_s_line_state_gives_the_same_answer() {
    let text = "--[[\nlocal hidden = 1\n]]\nlocal shown = 1\nprint(\"sh\nsh";
    for caret in [text.len(), text.len() - 3] {
        let line_start = text[..caret].rfind('\n').map_or(0, |index| index + 1);
        let state = state_at_line(text, line_start);
        let slow = complete_in(text, caret, "Script", Api::shared(), None);
        let fast = complete_with(text, caret, "Script", Api::shared(), None, Some(state));
        assert_eq!(slow, fast);
    }
}

#[test]
fn plain_lua_completes_lua() {
    use crate::highlight::{set_dialect, Dialect};
    let before = set_dialect(Dialect::Lua55);
    assert!(has("go|", "goto"));
    assert!(has("glo|", "global"));
    assert!(has("utf|", "utf8"));
    assert!(has("string.|", "pack"));
    assert!(has("io.|", "write"));
    // Nothing of Roblox's, nor Luau's own words.
    assert!(!has("wor|", "workspace"));
    assert!(!has("ta|", "task"));
    assert!(!has("cont|", "continue"));
    assert!(!has(r#"game:GetService("Play|")"#, "Players"));
    set_dialect(Dialect::Luau);
    assert!(has("wor|", "workspace"));
    assert!(has("cons|", "const"));
    assert!(has("cont|", "continue"));
    set_dialect(before);
}
