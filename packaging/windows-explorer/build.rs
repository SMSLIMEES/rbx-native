//! The exe's icon (Roblox Studio's Workspace icon) and version info.

fn main() {
    println!("cargo:rerun-if-changed=../icons/workspace.ico");
    #[cfg(windows)]
    {
        let mut res = winresource::WindowsResource::new();
        // Resource 1: the window icon is loaded from it too.
        res.set_icon_with_id("../icons/workspace.ico", "1");
        res.set("ProductName", "RobloxExplorer");
        res.set("FileDescription", "RobloxExplorer");
        res.set("CompanyName", "rbx-native");
        res.set("LegalCopyright", "MIT");
        if let Err(err) = res.compile() {
            panic!("could not embed the icon: {err}");
        }
    }
}
