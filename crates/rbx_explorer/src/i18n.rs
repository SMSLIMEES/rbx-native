//! The interface language: Russian (the default) or English.
//!
//! Strings stay next to the code that shows them, in both languages:
//! `tr!("Сохранить", "Save")` picks one, and `trf!` is the same for
//! `format!` strings (`trf!("Удалено: {name}", "Deleted: {name}")`).

use std::cell::Cell;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Ru,
    En,
}

impl Lang {
    /// The code stored in settings and given to the host (`ru`/`en`).
    pub fn code(self) -> &'static str {
        match self {
            Lang::Ru => "ru",
            Lang::En => "en",
        }
    }

    pub fn from_code(code: &str) -> Option<Lang> {
        let code = code.trim().to_ascii_lowercase();
        if code.starts_with("ru") {
            Some(Lang::Ru)
        } else if code.starts_with("en") {
            Some(Lang::En)
        } else {
            None
        }
    }

    /// The language's own name, for the switch.
    pub fn native_name(self) -> &'static str {
        match self {
            Lang::Ru => "Русский",
            Lang::En => "English",
        }
    }
}

thread_local! {
    static LANG: Cell<Lang> = const { Cell::new(Lang::Ru) };
}

pub fn lang() -> Lang {
    LANG.with(Cell::get)
}

pub fn set_lang(lang: Lang) {
    LANG.with(|cell| cell.set(lang));
}

/// Whether the interface is in English.
pub fn en() -> bool {
    lang() == Lang::En
}

/// Picks the Russian or English literal for the current language.
#[macro_export]
macro_rules! tr {
    ($ru:expr, $en:expr $(,)?) => {
        if $crate::i18n::en() {
            $en
        } else {
            $ru
        }
    };
}

/// `format!` with a Russian and an English template.
#[macro_export]
macro_rules! trf {
    ($ru:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::en() {
            format!($en $(, $arg)*)
        } else {
            format!($ru $(, $arg)*)
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn macros_follow_the_language() {
        set_lang(Lang::En);
        let name = "x";
        assert_eq!(trf!("Удалено: {name}", "Deleted: {name}"), "Deleted: x");
        assert_eq!(tr!("Да", "Yes"), "Yes");
        set_lang(Lang::Ru);
        assert_eq!(tr!("Да", "Yes"), "Да");
    }
}
