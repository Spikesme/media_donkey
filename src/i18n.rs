//! Language: German or English. "Auto" follows the system language:
//! German systems get German, every other language gets English.

use std::sync::atomic::{AtomicBool, Ordering};

use serde::{Deserialize, Serialize};

static GERMAN: AtomicBool = AtomicBool::new(true);

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize, Default)]
pub enum LangChoice {
    #[default]
    Auto,
    German,
    English,
}

/// Is the system set to German?
pub fn system_is_german() -> bool {
    sys_locale::get_locales()
        .next()
        .or_else(sys_locale::get_locale)
        .map(|l| l.to_ascii_lowercase().starts_with("de"))
        .unwrap_or(false)
}

pub fn apply(choice: LangChoice) {
    let de = match choice {
        LangChoice::Auto => system_is_german(),
        LangChoice::German => true,
        LangChoice::English => false,
    };
    GERMAN.store(de, Ordering::Relaxed);
}

#[inline]
pub fn is_de() -> bool {
    GERMAN.load(Ordering::Relaxed)
}

/// Pick the German or English text.
#[inline]
pub fn t(de: &'static str, en: &'static str) -> &'static str {
    if is_de() { de } else { en }
}

/// Like `format!`, with a German and an English version.
#[macro_export]
macro_rules! tf {
    ($de:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::i18n::is_de() { format!($de $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}
