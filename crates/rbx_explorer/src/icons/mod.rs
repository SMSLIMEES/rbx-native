//! Which icon, and which tonal container (`k-*` in `web/style.css`), a class
//! is drawn with in the Explorer. Monochrome Material Symbols tinted by class
//! family, so a script, a part and a GUI object read apart at a glance
//! without leaving the theme's palette.

pub mod symbols;

use rbx_reflection::ReflectionDatabase;

/// The family a class belongs to, which picks its icon container colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Family {
    Script,
    LocalScript,
    Module,
    Service,
    Container,
    Part,
    Gui,
    Value,
    Effect,
    Other,
}

impl Family {
    pub fn css(self) -> &'static str {
        match self {
            Family::Script => "k-script",
            Family::LocalScript => "k-local",
            Family::Module => "k-module",
            Family::Service => "k-service",
            Family::Container => "k-container",
            Family::Part => "k-part",
            Family::Gui => "k-gui",
            Family::Value => "k-value",
            Family::Effect => "k-fx",
            Family::Other => "k-other",
        }
    }
}

/// Exact classes first; the first matching superclass rule after.
const EXACT: &[(&str, &str, Family)] = &[
    ("Script", symbols::C_SCRIPT, Family::Script),
    ("LocalScript", symbols::C_LOCAL_SCRIPT, Family::LocalScript),
    ("ModuleScript", symbols::C_MODULE_SCRIPT, Family::Module),
    ("Workspace", symbols::C_PUBLIC, Family::Service),
    ("Players", symbols::C_GROUP, Family::Service),
    ("Lighting", symbols::C_SUN, Family::Service),
    ("MaterialService", symbols::C_TEXTURE, Family::Service),
    ("ReplicatedFirst", symbols::C_BOLT, Family::Service),
    ("ReplicatedStorage", symbols::C_INVENTORY, Family::Service),
    ("ServerScriptService", symbols::C_DNS, Family::Service),
    ("ServerStorage", symbols::C_DATABASE, Family::Service),
    ("StarterGui", symbols::C_DASHBOARD, Family::Service),
    ("StarterPack", symbols::C_BACKPACK, Family::Service),
    ("StarterPlayer", symbols::C_HUMAN, Family::Service),
    ("StarterPlayerScripts", symbols::C_FOLDER, Family::Container),
    (
        "StarterCharacterScripts",
        symbols::C_FOLDER,
        Family::Container,
    ),
    ("Teams", symbols::C_GROUPS, Family::Service),
    ("Team", symbols::C_FLAG, Family::Value),
    ("SoundService", symbols::C_VOLUME, Family::Service),
    ("SoundGroup", symbols::C_VOLUME, Family::Container),
    ("Sound", symbols::C_MUSIC, Family::Effect),
    ("TextChatService", symbols::C_CHAT, Family::Service),
    ("Chat", symbols::C_CHAT, Family::Service),
    ("Folder", symbols::C_FOLDER, Family::Container),
    ("Configuration", symbols::C_SETTINGS, Family::Container),
    ("Model", symbols::C_CUBE, Family::Container),
    ("Actor", symbols::C_CUBE, Family::Container),
    ("WorldModel", symbols::C_CUBE, Family::Container),
    ("Tool", symbols::C_TOOL, Family::Container),
    ("Accessory", symbols::C_CHECKROOM, Family::Container),
    ("Accoutrement", symbols::C_CHECKROOM, Family::Container),
    ("Hat", symbols::C_CHECKROOM, Family::Container),
    ("Shirt", symbols::C_CHECKROOM, Family::Value),
    ("Pants", symbols::C_CHECKROOM, Family::Value),
    ("ShirtGraphic", symbols::C_CHECKROOM, Family::Value),
    ("Humanoid", symbols::C_PERSON, Family::Other),
    ("HumanoidDescription", symbols::C_PERSON, Family::Value),
    ("Camera", symbols::C_VIDEOCAM, Family::Other),
    ("Terrain", symbols::C_TERRAIN, Family::Part),
    ("TerrainRegion", symbols::C_LANDSCAPE, Family::Value),
    ("SpawnLocation", symbols::C_FLAG, Family::Part),
    ("Seat", symbols::C_CHAIR, Family::Part),
    ("VehicleSeat", symbols::C_CHAIR, Family::Part),
    ("UnionOperation", symbols::C_JOIN, Family::Part),
    ("NegateOperation", symbols::C_JOIN, Family::Part),
    ("IntersectOperation", symbols::C_JOIN, Family::Part),
    ("MeshPart", symbols::C_CATEGORY, Family::Part),
    ("WedgePart", symbols::C_SHAPES, Family::Part),
    ("CornerWedgePart", symbols::C_SHAPES, Family::Part),
    ("TrussPart", symbols::C_GRID, Family::Part),
    ("SpecialMesh", symbols::C_CATEGORY, Family::Value),
    ("BlockMesh", symbols::C_CATEGORY, Family::Value),
    ("Decal", symbols::C_IMAGE, Family::Value),
    ("Texture", symbols::C_WALLPAPER, Family::Value),
    ("SurfaceAppearance", symbols::C_PALETTE, Family::Value),
    ("MaterialVariant", symbols::C_PALETTE, Family::Value),
    ("ScreenGui", symbols::C_DASHBOARD, Family::Gui),
    ("SurfaceGui", symbols::C_WEB, Family::Gui),
    ("BillboardGui", symbols::C_WEB, Family::Gui),
    ("Frame", symbols::C_FRAME, Family::Gui),
    ("ScrollingFrame", symbols::C_SWAP_VERT, Family::Gui),
    ("CanvasGroup", symbols::C_FRAME, Family::Gui),
    ("ViewportFrame", symbols::C_VIDEOCAM, Family::Gui),
    ("TextLabel", symbols::C_TITLE, Family::Gui),
    ("TextButton", symbols::C_BUTTON, Family::Gui),
    ("ImageButton", symbols::C_BUTTON, Family::Gui),
    ("ImageLabel", symbols::C_IMAGE, Family::Gui),
    ("TextBox", symbols::C_TEXT_FIELDS, Family::Gui),
    ("UICorner", symbols::C_ROUNDED_CORNER, Family::Value),
    ("RemoteEvent", symbols::C_CELL_TOWER, Family::Value),
    (
        "UnreliableRemoteEvent",
        symbols::C_CELL_TOWER,
        Family::Value,
    ),
    ("RemoteFunction", symbols::C_SYNC, Family::Value),
    ("BindableEvent", symbols::C_NOTIFICATIONS, Family::Value),
    ("BindableFunction", symbols::C_FUNCTIONS, Family::Value),
    ("Attachment", symbols::C_LOCATION, Family::Value),
    ("Bone", symbols::C_LOCATION, Family::Value),
    ("Animation", symbols::C_RUN, Family::Value),
    ("Animator", symbols::C_ANIMATION, Family::Value),
    ("AnimationController", symbols::C_ANIMATION, Family::Value),
    ("KeyframeSequence", symbols::C_ANIMATION, Family::Value),
    ("Sky", symbols::C_WALLPAPER, Family::Effect),
    ("Atmosphere", symbols::C_FOGGY, Family::Effect),
    ("Clouds", symbols::C_CLOUD, Family::Effect),
    ("Fire", symbols::C_FIRE, Family::Effect),
    ("Smoke", symbols::C_CLOUD, Family::Effect),
    ("Sparkles", symbols::C_SPARKLES, Family::Effect),
    ("ParticleEmitter", symbols::C_SPARKLES, Family::Effect),
    ("Beam", symbols::C_HIGHLIGHT, Family::Effect),
    ("Trail", symbols::C_SPEED, Family::Effect),
    ("Highlight", symbols::C_HIGHLIGHT, Family::Effect),
    ("Explosion", symbols::C_STAR, Family::Effect),
    ("ProximityPrompt", symbols::C_TOUCH, Family::Value),
    ("ClickDetector", symbols::C_TOUCH, Family::Value),
    ("DragDetector", symbols::C_TOUCH, Family::Value),
    ("PackageLink", symbols::C_LINK, Family::Value),
    ("ObjectValue", symbols::C_LINK, Family::Value),
    ("Weld", symbols::C_LINK, Family::Value),
    ("WeldConstraint", symbols::C_LINK, Family::Value),
    ("Motor6D", symbols::C_LINK, Family::Value),
    ("Pose", symbols::C_PIN, Family::Value),
];

/// Superclass rules, tried in order after [`EXACT`].
const ANCESTORS: &[(&str, &str, Family)] = &[
    ("BasePart", symbols::C_PART, Family::Part),
    ("PostEffect", symbols::C_BLUR, Family::Effect),
    ("Light", symbols::C_LIGHTBULB, Family::Effect),
    ("GuiObject", symbols::C_FRAME, Family::Gui),
    ("LayerCollector", symbols::C_DASHBOARD, Family::Gui),
    ("UIComponent", symbols::C_TUNE, Family::Value),
    ("ValueBase", symbols::C_VARIABLES, Family::Value),
    ("Constraint", symbols::C_LINK, Family::Value),
    ("JointInstance", symbols::C_LINK, Family::Value),
    ("BodyMover", symbols::C_SPEED, Family::Value),
    ("LuaSourceContainer", symbols::C_SCRIPT, Family::Script),
    ("Clothing", symbols::C_CHECKROOM, Family::Value),
    ("DataModelMesh", symbols::C_CATEGORY, Family::Value),
    ("PVInstance", symbols::C_CUBE, Family::Container),
];

/// The icon path and family of a row of `class`.
pub fn class_icon(class: &str) -> (&'static str, Family) {
    if let Some((_, icon, family)) = EXACT.iter().find(|(name, _, _)| *name == class) {
        return (icon, *family);
    }
    let database = ReflectionDatabase::shared();
    for (ancestor, icon, family) in ANCESTORS {
        if database.is_subclass_of(class, ancestor) {
            return (icon, *family);
        }
    }
    if crate::explorer::services::is_known_service(class) {
        return (symbols::C_SETTINGS, Family::Service);
    }
    (symbols::C_EXTENSION, Family::Other)
}

/// `<svg class="{class}">` holding the icon `path`.
pub fn svg(path: &str, class: &str) -> String {
    format!("<svg class=\"{class}\" viewBox=\"0 -960 960 960\"><path d=\"{path}\"/></svg>")
}

/// The usual 24px icon.
pub fn icon(path: &str) -> String {
    svg(path, "i")
}

/// Roblox Studio's Workspace icon, the app's logo (`packaging/icons/workspace.svg`).
pub const LOGO: &str = r##"<svg class="logo" aria-hidden="true" xmlns="http://www.w3.org/2000/svg" viewBox="0 0 960 960"><defs><clipPath id="ws-clip"><circle cx="480" cy="480" r="324"/></clipPath></defs><circle cx="480" cy="480" r="400" fill="#5288F1"/><circle cx="480" cy="480" r="324" fill="#1063C5"/><g clip-path="url(#ws-clip)"><path fill="#33DE59" d="M 774 234 C 765 236, 760 240, 736 263 C 714 285, 702 294, 682 305 C 669 312, 660 315, 640 320 C 601 330, 580 348, 579 374 C 578 399, 592 410, 630 417 C 671 424, 682 430, 716 464 C 756 502, 760 504, 815 505 C 876 505, 879 503, 880 455 C 880 423, 879 418, 870 401 C 862 384, 861 381, 860 360 C 859 340, 857 334, 851 322 C 848 318, 843 307, 839 300 C 832 285, 829 282, 810 258 C 790 235, 785 232, 774 234 M 116 325 C 106 329, 101 338, 100 359 C 99 379, 98 384, 90 400 C 76 427, 75 530, 88 555 C 96 572, 97 574, 99 581 C 99 584, 100 590, 100 594 C 100 614, 103 627, 110 640 C 113 644, 118 653, 121 660 C 128 675, 130 677, 141 691 C 152 704, 154 707, 160 720 C 170 742, 211 785, 228 791 C 245 796, 261 786, 287 754 C 307 728, 323 717, 363 696 C 390 683, 433 667, 470 656 C 526 640, 542 626, 538 596 C 533 562, 517 556, 405 542 C 319 532, 307 528, 295 510 C 280 487, 292 465, 327 454 C 367 441, 380 413, 357 390 C 344 377, 283 365, 209 360 C 192 359, 190 358, 177 350 C 172 346, 164 342, 159 340 C 154 338, 146 334, 139 331 C 127 324, 122 323, 116 325"/><path fill="#FFFFFF" d="M 424 81 C 397 85, 378 117, 388 143 C 388 146, 392 153, 395 160 C 402 174, 403 177, 408 201 C 411 217, 411 232, 409 242 C 409 245, 407 254, 405 262 C 395 307, 404 338, 430 351 C 449 360, 462 355, 486 326 C 519 286, 537 273, 577 261 C 623 248, 643 231, 664 189 C 685 147, 684 135, 653 118 C 624 102, 624 102, 599 100 C 579 99, 573 98, 561 90 C 551 85, 545 82, 536 81 C 528 80, 433 80, 424 81 M 584 482 C 571 485, 559 496, 544 519 C 525 548, 524 554, 532 575 C 542 598, 541 614, 530 628 C 520 640, 510 645, 469 657 C 458 660, 443 665, 436 668 C 429 671, 417 675, 409 678 C 354 697, 311 723, 288 753 C 284 759, 278 767, 275 770 C 255 794, 267 821, 303 841 C 310 844, 320 850, 325 852 C 335 858, 341 859, 363 860 C 381 861, 387 863, 399 870 C 417 880, 419 880, 481 880 C 543 880, 541 880, 565 868 C 575 862, 580 861, 600 860 C 651 857, 669 832, 650 794 C 646 785, 641 774, 639 770 C 637 766, 633 759, 631 754 C 623 739, 622 739, 623 670 C 623 600, 622 604, 631 567 C 638 540, 640 530, 638 519 C 634 492, 609 475, 584 482"/></g></svg>"##;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn families() {
        assert_eq!(class_icon("Script").1, Family::Script);
        assert_eq!(class_icon("Part").1, Family::Part);
        assert_eq!(class_icon("Part").0, symbols::C_PART);
        assert_eq!(class_icon("PointLight").1, Family::Effect);
        assert_eq!(class_icon("StringValue").1, Family::Value);
        assert_eq!(class_icon("UIListLayout").1, Family::Value);
        assert_eq!(class_icon("Workspace").1, Family::Service);
        assert_eq!(class_icon("ImageLabel").1, Family::Gui);
        assert_eq!(class_icon("NoSuchClassAnywhere").1, Family::Other);
    }
}
