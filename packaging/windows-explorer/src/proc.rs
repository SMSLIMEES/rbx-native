//! Child processes (curl, git, rojo, wally, tar) without console windows.

use std::ffi::OsStr;
use std::process::Command;

/// `program`, ready to configure: on Windows it opens no console window.
pub fn command(program: impl AsRef<OsStr>) -> Command {
    #[allow(unused_mut)]
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW);
    }
    command
}

/// A program that ships with Windows (`curl.exe`, `tar.exe`): the one in
/// System32, so a Git or MSYS copy earlier in `PATH` isn't picked.
pub fn system_tool(name: &str) -> std::path::PathBuf {
    if cfg!(windows) {
        if let Some(root) = std::env::var_os("SystemRoot") {
            let path = std::path::PathBuf::from(root)
                .join("System32")
                .join(format!("{name}.exe"));
            if path.is_file() {
                return path;
            }
        }
    }
    std::path::PathBuf::from(name)
}
