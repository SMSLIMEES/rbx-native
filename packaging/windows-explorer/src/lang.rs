//! The language of the host's own messages (the page tells it, `setLang`).

use std::sync::atomic::{AtomicBool, Ordering};

static ENGLISH: AtomicBool = AtomicBool::new(false);

pub fn set_english(on: bool) {
    ENGLISH.store(on, Ordering::Relaxed);
}

pub fn english() -> bool {
    ENGLISH.load(Ordering::Relaxed)
}

/// `ru` or `en`, whichever the interface speaks.
pub fn t(ru: &str, en: &str) -> String {
    if english() { en } else { ru }.to_string()
}
