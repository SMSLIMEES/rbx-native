//! RobloxExplorer: a phone app to browse Roblox places and models (`.rbxl`,
//! `.rbxm`, `.rbxlx`, `.rbxmx`) in Studio's Explorer hierarchy, inspect
//! properties, and read and edit their scripts, in Material 3.
//!
//! Everything but the DOM glue is plain Rust tested on every target:
//! [`document`] opens and saves files, [`cloud`] reads the Roblox account
//! summary, [`explorer`] orders and filters the
//! tree, [`highlight`] colours Luau, [`ui`] writes the screens' HTML. The
//! wasm side (`web`, only on wasm32) wires it to a WebView page.

#[macro_use]
pub mod i18n;
pub mod cloud;
pub mod complete;
pub mod desk_ui;
pub mod document;
pub mod edit;
pub mod edit_ui;
pub mod explorer;
pub mod git;
pub mod highlight;
pub mod history;
pub mod icons;
pub mod local;
pub mod props;
pub mod rojo;
pub mod save_ui;
pub mod settings;
pub mod textops;
pub mod typecheck;
pub mod ui;

#[cfg(target_arch = "wasm32")]
mod web;
