//! Languages: German on a German system, English everywhere else.
use std::sync::OnceLock;

pub fn german() -> bool {
    static GERMAN: OnceLock<bool> = OnceLock::new();
    *GERMAN.get_or_init(|| is_german(&sys_locale::get_locale().unwrap_or_default()))
}

fn is_german(locale: &str) -> bool {
    locale.split(['-', '_', '.']).next().is_some_and(|l| l.eq_ignore_ascii_case("de"))
}

/// Picks the text for the current language.
pub fn t(de: &'static str, en: &'static str) -> &'static str {
    if german() { de } else { en }
}

/// Like `format!`, with a German and an English pattern.
#[macro_export]
macro_rules! tf {
    ($de:literal, $en:literal $(, $arg:expr)* $(,)?) => {
        if $crate::lang::german() { format!($de $(, $arg)*) } else { format!($en $(, $arg)*) }
    };
}

#[cfg(test)]
mod tests {
    #[test]
    fn german_only_for_german() {
        assert!(["de", "de-DE", "de_AT.UTF-8", "DE-ch"].iter().all(|l| super::is_german(l)));
        assert!(!["", "en-DE", "uk-UA", "C", "den"].iter().any(|l| super::is_german(l)));
    }
}
