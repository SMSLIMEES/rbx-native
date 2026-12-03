//! HTTPS through the `curl.exe` that ships with Windows 10 and 11 (it uses
//! the system's TLS and certificate store), so the exe carries no TLS stack
//! of its own. Blocking: call off the UI thread.
//!
//! Secrets never go on a command line: curl reads the whole request — URL,
//! headers, cookie — as a config file on its standard input (`-K -`).

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::Value;

use crate::lang::t;
use crate::proc::{command, system_tool};

pub const USER_AGENT: &str = "RobloxExplorer/1.0 (Windows)";

pub struct Request<'a> {
    pub method: &'a str,
    pub url: &'a str,
    pub headers: Vec<(String, String)>,
    pub body: Option<&'a [u8]>,
    pub user_agent: &'a str,
    /// Seconds for the whole transfer.
    pub timeout: u64,
    /// Writes the body here instead of returning it (downloads).
    pub output: Option<&'a Path>,
}

impl<'a> Request<'a> {
    pub fn new(method: &'a str, url: &'a str) -> Request<'a> {
        Request {
            method,
            url,
            headers: Vec::new(),
            body: None,
            user_agent: USER_AGENT,
            timeout: 120,
            output: None,
        }
    }

    pub fn header(mut self, name: &str, value: &str) -> Request<'a> {
        self.headers.push((name.to_string(), value.to_string()));
        self
    }

    pub fn body(mut self, body: &'a [u8], content_type: &str) -> Request<'a> {
        self.body = Some(body);
        self.header("Content-Type", content_type)
    }
}

pub struct Response {
    pub code: u16,
    pub body: Vec<u8>,
    /// The final response's headers (names in lower case).
    pub headers: Vec<(String, String)>,
}

impl Response {
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }

    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or(Value::Null)
    }

    pub fn header(&self, name: &str) -> Option<&str> {
        let name = name.to_ascii_lowercase();
        self.headers
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, value)| value.as_str())
    }
}

/// A string in a curl config file.
fn quoted(text: &str) -> String {
    let mut out = String::with_capacity(text.len() + 2);
    out.push('"');
    for c in text.chars() {
        match c {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' | '\r' => out.push(' '),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A fresh scratch folder for one request; removed when dropped.
struct Scratch(PathBuf);

impl Scratch {
    fn new() -> std::io::Result<Scratch> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "rbxexplorer-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(Scratch(dir))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// The curl config for `request` (without the scratch-file lines).
pub fn config(request: &Request) -> String {
    let mut out = String::new();
    out.push_str(&format!("url = {}\n", quoted(request.url)));
    out.push_str(&format!("request = {}\n", quoted(request.method)));
    out.push_str(&format!("user-agent = {}\n", quoted(request.user_agent)));
    out.push_str("header = \"Accept: application/json, */*\"\n");
    for (name, value) in &request.headers {
        out.push_str(&format!(
            "header = {}\n",
            quoted(&format!("{name}: {value}"))
        ));
    }
    out.push_str("silent\nshow-error\nlocation\ncompressed\n");
    out.push_str("connect-timeout = 20\n");
    out.push_str(&format!("max-time = {}\n", request.timeout));
    out
}

/// The headers of the last response in a `--dump-header` file (a redirect
/// writes one block per hop).
pub fn last_headers(text: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for line in text.lines() {
        let line = line.trim_end_matches('\r');
        if line.starts_with("HTTP/") {
            out.clear();
        } else if let Some((name, value)) = line.split_once(':') {
            out.push((name.trim().to_ascii_lowercase(), value.trim().to_string()));
        }
    }
    out
}

pub fn send(request: &Request) -> Result<Response, String> {
    let fail = |err: &dyn std::fmt::Display| {
        format!(
            "{}: {err}",
            t("Нет связи с сервером", "Can't reach the server")
        )
    };
    let scratch = Scratch::new().map_err(|e| fail(&e))?;
    let body_file = scratch.0.join("body");
    let header_file = scratch.0.join("headers");
    let mut config = config(request);
    if let Some(body) = request.body {
        let upload = scratch.0.join("upload");
        std::fs::write(&upload, body).map_err(|e| fail(&e))?;
        config.push_str(&format!(
            "data-binary = {}\n",
            quoted(&format!("@{}", upload.display()))
        ));
    }
    let output = request
        .output
        .map(Path::to_path_buf)
        .unwrap_or(body_file.clone());
    config.push_str(&format!(
        "output = {}\n",
        quoted(&output.display().to_string())
    ));
    config.push_str(&format!(
        "dump-header = {}\n",
        quoted(&header_file.display().to_string())
    ));
    config.push_str("write-out = \"%{http_code}\"\n");
    let mut child = command(system_tool("curl"))
        .args(["-K", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| {
            format!(
                "{}: {e}",
                t("Не удалось запустить curl.exe", "Couldn't start curl.exe")
            )
        })?;
    if let Some(mut stdin) = child.stdin.take() {
        let _ = stdin.write_all(config.as_bytes());
    }
    let result = child.wait_with_output().map_err(|e| fail(&e))?;
    let code: u16 = String::from_utf8_lossy(&result.stdout)
        .trim()
        .parse()
        .unwrap_or(0);
    if !result.status.success() || code == 0 {
        let message = String::from_utf8_lossy(&result.stderr).trim().to_string();
        let message = message
            .strip_prefix("curl: ")
            .unwrap_or(&message)
            .to_string();
        return Err(fail(&if message.is_empty() {
            format!("curl {}", result.status)
        } else {
            message
        }));
    }
    let headers = last_headers(&std::fs::read_to_string(&header_file).unwrap_or_default());
    let body = if request.output.is_some() {
        Vec::new()
    } else {
        std::fs::read(&body_file).unwrap_or_default()
    };
    Ok(Response {
        code,
        body,
        headers,
    })
}

/// A gzip file's contents (Roblox's CDN keeps places gzipped); anything
/// else as it is.
pub fn gunzip(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    if bytes.len() < 18 || bytes[0] != 0x1f || bytes[1] != 0x8b || bytes[2] != 8 {
        return Ok(bytes);
    }
    let flags = bytes[3];
    let mut at = 10usize;
    let bad = || {
        t(
            "Файл плейса повреждён (gzip).",
            "The place file is damaged (gzip).",
        )
    };
    if flags & 4 != 0 {
        let len = *bytes.get(at).ok_or_else(bad)? as usize
            | (*bytes.get(at + 1).ok_or_else(bad)? as usize) << 8;
        at += 2 + len;
    }
    for flag in [8u8, 16] {
        if flags & flag != 0 {
            while *bytes.get(at).ok_or_else(bad)? != 0 {
                at += 1;
            }
            at += 1;
        }
    }
    if flags & 2 != 0 {
        at += 2;
    }
    let data = bytes.get(at..bytes.len() - 8).ok_or_else(bad)?;
    miniz_oxide::inflate::decompress_to_vec(data).map_err(|_| bad())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes_config_values() {
        assert_eq!(quoted(r#"a"b\c"#), r#""a\"b\\c""#);
        let request = Request::new("POST", "https://x.test/a?b=1").header("Cookie", "k=\"v\"");
        let text = config(&request);
        assert!(text.contains("url = \"https://x.test/a?b=1\"\n"));
        assert!(text.contains("header = \"Cookie: k=\\\"v\\\"\"\n"));
    }

    #[test]
    fn reads_the_last_header_block() {
        let text =
            "HTTP/1.1 302 Found\r\nLocation: x\r\n\r\nHTTP/2 403\r\nX-CSRF-Token: abc\r\n\r\n";
        assert_eq!(
            last_headers(text),
            vec![("x-csrf-token".to_string(), "abc".to_string())]
        );
    }

    #[test]
    fn unzips_gzip() {
        // `printf 'hello' | gzip -n`
        let gz = vec![
            0x1f, 0x8b, 8, 0, 0, 0, 0, 0, 0, 3, 0xcb, 0x48, 0xcd, 0xc9, 0xc9, 0x07, 0, 0x86, 0xa6,
            0x10, 0x36, 5, 0, 0, 0,
        ];
        assert_eq!(gunzip(gz).unwrap(), b"hello");
        assert_eq!(gunzip(b"plain".to_vec()).unwrap(), b"plain");
    }

    #[test]
    fn talks_to_a_server() {
        if std::env::var_os("NET_TEST").is_none() {
            return;
        }
        let response = send(&Request::new("GET", "https://api.github.com/zen")).unwrap();
        assert_eq!(response.code, 200);
        assert!(!response.body.is_empty());
    }
}
