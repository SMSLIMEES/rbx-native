//! Local copies of Roblox places: what a save that couldn't reach Roblox
//! (or "save locally") leaves in `%LOCALAPPDATA%\RobloxExplorer\local`,
//! kept until the place is saved to Roblox. Each copy is two files named
//! after the place: `<place>.place` (the bytes, binary or XML as the page
//! sent them) and `<place>.json` (its universe, file name, size and time).
//! The page's side is `crates/rbx_explorer/src/local.rs`.

use std::io;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{json, Value};

pub struct Store {
    dir: PathBuf,
}

/// A place ID: digits only (it names the files).
fn valid(id: &str) -> bool {
    !id.is_empty() && id.len() <= 24 && id.bytes().all(|b| b.is_ascii_digit())
}

fn bad_id() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, "not a place ID")
}

fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// Writes `bytes` beside `path` first, then moves them over it: a crash
/// mid-write leaves the old copy, not half a place.
fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let temp = path.with_extension("tmp");
    std::fs::write(&temp, bytes)?;
    std::fs::rename(&temp, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temp);
    })
}

impl Store {
    pub fn new(dir: PathBuf) -> Store {
        Store { dir }
    }

    fn data(&self, place: &str) -> PathBuf {
        self.dir.join(format!("{place}.place"))
    }

    fn meta(&self, place: &str) -> PathBuf {
        self.dir.join(format!("{place}.json"))
    }

    /// Every copy whose bytes are there, newest first.
    pub fn list(&self) -> Vec<Value> {
        let Ok(entries) = std::fs::read_dir(&self.dir) else {
            return Vec::new();
        };
        let mut list: Vec<Value> = entries
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if path.extension()? != "json" {
                    return None;
                }
                let place = path.file_stem()?.to_str()?.to_string();
                if !valid(&place) || !self.data(&place).is_file() {
                    return None;
                }
                let text = std::fs::read_to_string(&path).ok()?;
                let mut value: Value = serde_json::from_str(&text).ok()?;
                value.as_object()?;
                value["place"] = json!(place);
                Some(value)
            })
            .collect();
        list.sort_by_key(|value| std::cmp::Reverse(value["time"].as_u64().unwrap_or(0)));
        list
    }

    pub fn json(&self) -> String {
        serde_json::to_string(&self.list()).unwrap_or_else(|_| "[]".into())
    }

    /// Keeps `bytes` as `place`'s copy (replacing an older one).
    pub fn save(&self, universe: &str, place: &str, name: &str, bytes: &[u8]) -> io::Result<()> {
        if !valid(place) || !(universe.is_empty() || valid(universe)) {
            return Err(bad_id());
        }
        if bytes.is_empty() {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "nothing to save",
            ));
        }
        std::fs::create_dir_all(&self.dir)?;
        write_atomic(&self.data(place), bytes)?;
        let meta = json!({
            "universe": universe,
            "place": place,
            "name": name,
            "size": bytes.len(),
            "time": now_ms(),
        });
        write_atomic(&self.meta(place), meta.to_string().as_bytes())
    }

    /// `place`'s copy: its details and bytes.
    pub fn read(&self, place: &str) -> io::Result<(Value, Vec<u8>)> {
        if !valid(place) {
            return Err(bad_id());
        }
        let bytes = std::fs::read(self.data(place))?;
        let meta = std::fs::read_to_string(self.meta(place))
            .ok()
            .and_then(|text| serde_json::from_str::<Value>(&text).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        Ok((meta, bytes))
    }

    /// Lets `place`'s copy go (it reached Roblox, or the user said so).
    pub fn discard(&self, place: &str) {
        if valid(place) {
            let _ = std::fs::remove_file(self.data(place));
            let _ = std::fs::remove_file(self.meta(place));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keeps_and_lets_go() {
        let dir = std::env::temp_dir().join(format!("rbx-local-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let store = Store::new(dir.clone());
        assert!(store.list().is_empty());
        store.save("1", "20", "A.rbxl", b"one").unwrap();
        std::thread::sleep(std::time::Duration::from_millis(5));
        store.save("1", "30", "B.rbxl", b"two!").unwrap();
        let list = store.list();
        assert_eq!(list.len(), 2);
        assert_eq!(list[0]["place"], "30");
        assert_eq!(list[0]["size"], 4);
        // Saving again replaces.
        store.save("1", "20", "A.rbxl", b"newer").unwrap();
        let (meta, bytes) = store.read("20").unwrap();
        assert_eq!(bytes, b"newer");
        assert_eq!(meta["name"], "A.rbxl");
        assert_eq!(store.list()[0]["place"], "20");
        store.discard("20");
        assert!(store.read("20").is_err());
        assert_eq!(store.list().len(), 1);
        // Names stay inside the folder.
        assert!(store.save("1", "../x", "x", b"x").is_err());
        assert!(store.save("1", "20", "x", b"").is_err());
        assert!(store.read("..").is_err());
        assert!(store.json().contains("\"30\""));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
