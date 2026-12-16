//! Key-based translations for backend messages shown in the interface.
//!
//! Every language lives in `locales/<code>.properties`; `build.rs` discovers
//! the files and compiles them into this crate, so adding a language only
//! requires adding a properties file. The frontend owns the choice and pushes
//! it here through `set_language`.

use std::sync::atomic::{AtomicUsize, Ordering};

/// A language file that can be offered by the interface.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Language {
    pub code: &'static str,
    pub name: &'static str,
    pub description: &'static str,
}

struct Locale {
    code: &'static str,
    name: &'static str,
    description: &'static str,
    entries: &'static [(&'static str, &'static str)],
}

include!(concat!(env!("OUT_DIR"), "/locales.rs"));

static CURRENT: AtomicUsize = AtomicUsize::new(DEFAULT_LOCALE_INDEX);

/// Selects a language by code (`en`, `zh`, `pt-BR`, or a primary tag such as
/// `en` for `en-US`). Unknown codes keep the current language.
pub fn set_language(code: &str) -> &'static str {
    let requested = code.trim().to_ascii_lowercase();
    let primary = requested
        .split(['-', '_'])
        .next()
        .unwrap_or_default()
        .to_string();
    let selected = LOCALES
        .iter()
        .position(|locale| locale.code.eq_ignore_ascii_case(&requested) && !requested.is_empty())
        .or_else(|| {
            LOCALES.iter().position(|locale| {
                locale
                    .code
                    .split(['-', '_'])
                    .next()
                    .is_some_and(|tag| !primary.is_empty() && tag.eq_ignore_ascii_case(&primary))
            })
        });
    if let Some(index) = selected {
        CURRENT.store(index, Ordering::Relaxed);
    }
    current_language()
}

/// Code of the language currently used for backend messages.
pub fn current_language() -> &'static str {
    LOCALES[CURRENT.load(Ordering::Relaxed)].code
}

/// All bundled languages in display order.
pub fn languages() -> Vec<Language> {
    LOCALES
        .iter()
        .map(|locale| Language {
            code: locale.code,
            name: locale.name,
            description: locale.description,
        })
        .collect()
}

/// Looks up a message in the current language, then in the fallback language.
/// A missing key is returned unchanged so it is easy to spot in the interface.
pub fn t(key: &'static str) -> &'static str {
    lookup(CURRENT.load(Ordering::Relaxed), key)
        .or_else(|| lookup(FALLBACK_LOCALE_INDEX, key))
        .unwrap_or(key)
}

/// Looks up a message and substitutes `{0}`, `{1}`, ... with `args`.
pub fn t_args<S: AsRef<str>>(key: &'static str, args: &[S]) -> String {
    let template = t(key);
    let bytes = template.as_bytes();
    let mut output = String::with_capacity(template.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'{' {
            let mut cursor = index + 1;
            let mut number: usize = 0;
            let mut digits = false;
            while cursor < bytes.len() && bytes[cursor].is_ascii_digit() {
                number = number
                    .saturating_mul(10)
                    .saturating_add((bytes[cursor] - b'0') as usize);
                cursor += 1;
                digits = true;
            }
            if digits && cursor < bytes.len() && bytes[cursor] == b'}' {
                match args.get(number) {
                    Some(argument) => output.push_str(argument.as_ref()),
                    None => output.push_str(&template[index..=cursor]),
                }
                index = cursor + 1;
                continue;
            }
        }
        let character = template[index..]
            .chars()
            .next()
            .expect("index starts a character");
        output.push(character);
        index += character.len_utf8();
    }
    output
}

fn lookup(locale: usize, key: &str) -> Option<&'static str> {
    let entries = LOCALES[locale].entries;
    entries
        .binary_search_by_key(&key, |(candidate, _)| *candidate)
        .ok()
        .map(|index| entries[index].1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn languages_are_discovered_from_files() {
        let languages = languages();
        assert!(languages.iter().any(|language| language.code == "zh"));
        assert!(languages.iter().any(|language| language.code == "en"));
        assert!(languages.iter().all(|language| !language.name.is_empty()));
    }

    #[test]
    fn known_keys_resolve_and_unknown_keys_fall_back_to_the_key() {
        assert!(!t("priority.high").is_empty());
        assert_eq!(t("missing.translation.key"), "missing.translation.key");
    }

    #[test]
    fn placeholders_are_replaced_by_index() {
        let message = t_args("github.error.generic", &["503", ": busy"]);
        assert!(message.contains("503") && message.contains(": busy"));
        assert!(!message.contains("{0}") && !message.contains("{1}"));
    }

    #[test]
    fn unknown_codes_keep_the_current_language() {
        let current = current_language();
        assert_eq!(set_language("not-a-language"), current);
    }
}
