//! The interface's language: French or English, the Mac's own unless the
//! settings choose one. Each string sits with its translation where it is
//! used, `l("Réglages", "Settings")`, so the two never drift apart and a
//! missing one does not compile.

use std::sync::atomic::{AtomicU8, Ordering};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Lang {
    Fr,
    En,
}

/// The language drawn this frame. French until `main` says otherwise, so
/// the tests read the strings they were written with.
static CURRENT: AtomicU8 = AtomicU8::new(0);

pub fn lang() -> Lang {
    match CURRENT.load(Ordering::Relaxed) {
        0 => Lang::Fr,
        _ => Lang::En,
    }
}

pub fn set(lang: Lang) {
    CURRENT.store(lang as u8, Ordering::Relaxed);
}

/// The string for the language on screen.
pub fn l<'a>(fr: &'a str, en: &'a str) -> &'a str {
    match lang() {
        Lang::Fr => fr,
        Lang::En => en,
    }
}

/// What the settings ask for: the Mac's language, or one of the two.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    System,
    Fixed(Lang),
}

impl Choice {
    /// As kept in the settings: 0 for the Mac's, 1 French, 2 English.
    pub fn from_code(code: u8) -> Self {
        match code {
            1 => Self::Fixed(Lang::Fr),
            2 => Self::Fixed(Lang::En),
            _ => Self::System,
        }
    }

    pub fn code(self) -> u8 {
        match self {
            Self::System => 0,
            Self::Fixed(Lang::Fr) => 1,
            Self::Fixed(Lang::En) => 2,
        }
    }

    pub fn resolve(self) -> Lang {
        match self {
            Self::System => system(),
            Self::Fixed(lang) => lang,
        }
    }
}

/// The Mac's language: French when the first language it prefers is a
/// French one, English for any other.
#[cfg(target_os = "macos")]
pub fn system() -> Lang {
    let languages = objc2_foundation::NSLocale::preferredLanguages();
    let first = languages.firstObject().map(|l| l.to_string());
    from_tag(first.as_deref().unwrap_or("en"))
}

/// The session's language, from the locale variables in the order the C
/// library reads them.
#[cfg(not(target_os = "macos"))]
pub fn system() -> Lang {
    let first = ["LC_ALL", "LC_MESSAGES", "LANG"]
        .into_iter()
        .filter_map(std::env::var_os)
        .find(|value| !value.is_empty());
    from_tag(first.as_deref().and_then(|v| v.to_str()).unwrap_or("en"))
}

/// A language tag as macOS ("fr-FR", "de") or a locale variable
/// ("fr_FR.UTF-8") gives it.
fn from_tag(tag: &str) -> Lang {
    if tag.to_ascii_lowercase().starts_with("fr") {
        Lang::Fr
    } else {
        Lang::En
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn french_tags_are_french_and_the_rest_english() {
        assert_eq!(from_tag("fr-FR"), Lang::Fr);
        assert_eq!(from_tag("fr-CA"), Lang::Fr);
        assert_eq!(from_tag("fr_FR.UTF-8"), Lang::Fr);
        assert_eq!(from_tag("en-GB"), Lang::En);
        assert_eq!(from_tag("de-DE"), Lang::En);
    }

    #[test]
    fn choices_keep_their_code() {
        for choice in [
            Choice::System,
            Choice::Fixed(Lang::Fr),
            Choice::Fixed(Lang::En),
        ] {
            assert_eq!(Choice::from_code(choice.code()), choice);
        }
    }
}
