//! Runtime UI translations from the web client's existing General Translation catalogs.
//!
//! The catalogs are keyed by the hash of their English source. Native does not run the GT
//! compiler, so this module indexes each catalog by its English text. Sources that occur with
//! different contextual translations stay in English unless a caller names the catalog key.

use crate::settings::{LANGUAGES, Language};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

const DEFAULT_LOCALE: &str = "en";

const CATALOGS: &[(&str, &str)] = &[
    (
        "en",
        include_str!("../../web/src/i18n/translations/en.json"),
    ),
    (
        "de",
        include_str!("../../web/src/i18n/translations/de.json"),
    ),
    (
        "es",
        include_str!("../../web/src/i18n/translations/es.json"),
    ),
    (
        "fr",
        include_str!("../../web/src/i18n/translations/fr.json"),
    ),
    (
        "ja",
        include_str!("../../web/src/i18n/translations/ja.json"),
    ),
    (
        "ko",
        include_str!("../../web/src/i18n/translations/ko.json"),
    ),
    (
        "pt-BR",
        include_str!("../../web/src/i18n/translations/pt-BR.json"),
    ),
    (
        "ru",
        include_str!("../../web/src/i18n/translations/ru.json"),
    ),
    (
        "zh",
        include_str!("../../web/src/i18n/translations/zh.json"),
    ),
];

#[derive(Debug)]
struct Catalog {
    by_source: HashMap<String, String>,
    by_key: HashMap<String, String>,
}

fn catalog(locale: &str) -> &'static Catalog {
    static CATALOGS_BY_LOCALE: OnceLock<HashMap<&'static str, Catalog>> = OnceLock::new();
    CATALOGS_BY_LOCALE
        .get_or_init(|| {
            let english: HashMap<String, String> = parse(DEFAULT_LOCALE);
            let mut by_source_keys: HashMap<&str, Vec<&str>> = HashMap::new();
            for (key, source) in &english {
                by_source_keys
                    .entry(source.as_str())
                    .or_default()
                    .push(key.as_str());
            }
            let mut catalogs = HashMap::new();
            for (locale, _) in CATALOGS {
                let by_key = parse(locale);
                let mut by_source: HashMap<String, Option<String>> = HashMap::new();
                if *locale != DEFAULT_LOCALE {
                    for (source, keys) in &by_source_keys {
                        let mut translations = keys
                            .iter()
                            .filter_map(|key| by_key.get(*key))
                            .filter(|value| !value.is_empty())
                            .collect::<Vec<_>>();
                        translations.sort();
                        translations.dedup();
                        if let [translation] = translations.as_slice() {
                            by_source.insert((*source).to_owned(), Some((*translation).clone()));
                        }
                    }
                }
                catalogs.insert(
                    *locale,
                    Catalog {
                        by_source: by_source
                            .into_iter()
                            .filter_map(|(source, translation)| {
                                translation.map(|translation| (source, translation))
                            })
                            .collect(),
                        by_key,
                    },
                );
            }
            catalogs
        })
        .get(locale)
        .unwrap_or_else(|| {
            // Every supported locale is in CATALOGS; this keeps a bad setting on English.
            CATALOGS_BY_LOCALE
                .get()
                .and_then(|catalogs| catalogs.get(DEFAULT_LOCALE))
                .expect("English catalog")
        })
}

fn parse(locale: &str) -> HashMap<String, String> {
    let json = CATALOGS
        .iter()
        .find(|(candidate, _)| *candidate == locale)
        .map(|(_, json)| *json)
        .unwrap_or("{}");
    serde_json::from_str::<HashMap<String, Value>>(json)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, value)| Some((key, value.as_str()?.to_owned())))
        .collect()
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveLocale {
    requested: Language,
    catalog_locale: String,
}

fn active() -> &'static RwLock<ActiveLocale> {
    static ACTIVE: OnceLock<RwLock<ActiveLocale>> = OnceLock::new();
    ACTIVE.get_or_init(|| {
        RwLock::new(ActiveLocale {
            requested: Language::DEFAULT,
            catalog_locale: DEFAULT_LOCALE.to_owned(),
        })
    })
}

/// Applies a saved language, using the host's locale list for System default and unknown values.
pub fn set_language(language: Language) {
    let system = sys_locale::get_locales().collect::<Vec<_>>();
    let catalog_locale = resolve_catalog_locale(language, &system);
    if let Ok(mut active) = active().write() {
        active.requested = language;
        active.catalog_locale = catalog_locale;
    }
}

pub fn current_locale() -> String {
    active()
        .read()
        .map(|active| active.catalog_locale.clone())
        .unwrap_or_else(|_| DEFAULT_LOCALE.to_owned())
}

/// Resolves a native English literal in the active catalog. Missing translations stay English.
pub fn text(source: &str) -> String {
    text_in(&current_locale(), source)
}

fn text_in(locale: &str, source: &str) -> String {
    if locale == DEFAULT_LOCALE {
        return source.to_owned();
    }
    catalog(&locale)
        .by_source
        .get(source)
        .cloned()
        .unwrap_or_else(|| source.to_owned())
}

/// Resolves an explicit catalog key for short words whose contextual translations differ.
pub fn key(key: &str) -> String {
    key_in(&current_locale(), key)
}

fn key_in(locale: &str, key: &str) -> String {
    let english = catalog(DEFAULT_LOCALE).by_key.get(key);
    if locale == DEFAULT_LOCALE {
        return english.cloned().unwrap_or_default();
    }
    catalog(&locale)
        .by_key
        .get(key)
        .cloned()
        .or_else(|| english.cloned())
        .unwrap_or_default()
}

pub fn resolve_catalog_locale(language: Language, system_locales: &[String]) -> String {
    let supported = LANGUAGES.iter().map(|(code, _)| *code).collect::<Vec<_>>();
    if let Some(code) = language.wire()
        && code != "system"
        && let Some(locale) = supported.iter().find(|locale| **locale == code)
    {
        return (*locale).to_owned();
    }
    for tag in system_locales {
        if let Some(locale) = match_supported_locale(tag, &supported) {
            return locale;
        }
    }
    DEFAULT_LOCALE.to_owned()
}

fn match_supported_locale(tag: &str, supported: &[&str]) -> Option<String> {
    let normalized = tag.trim().to_lowercase().replace('_', "-");
    if normalized.is_empty() {
        return None;
    }
    let language = normalized.split('-').next().unwrap_or_default();
    let base = extension_base(&normalized);
    let exact = supported.iter().copied().find(|locale| {
        let candidate = locale.to_lowercase();
        candidate == normalized || candidate == base
    });
    if exact.is_some() || is_traditional_chinese(&normalized) {
        return exact.map(str::to_owned);
    }
    supported
        .iter()
        .copied()
        .find(|locale| locale.to_lowercase() == language)
        .map(str::to_owned)
}

/// The BCP 47 base before a single-character extension such as `-u-nu-latn`.
fn extension_base(normalized: &str) -> &str {
    let mut offset = 0;
    for segment in normalized.split('-') {
        if offset > 0 && segment.len() == 1 && segment.chars().all(|ch| ch.is_ascii_alphanumeric())
        {
            return &normalized[..offset - 1];
        }
        offset += segment.len() + 1;
    }
    normalized
}

fn is_traditional_chinese(normalized: &str) -> bool {
    ["zh-hant", "zh-tw", "zh-hk", "zh-mo"]
        .iter()
        .any(|prefix| normalized == *prefix || normalized.starts_with(&format!("{prefix}-")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_and_system_locales_follow_the_web_matcher() {
        assert_eq!(
            resolve_catalog_locale(Language::Locale(1), &[]),
            "de".to_owned()
        );
        assert_eq!(
            resolve_catalog_locale(Language::System, &["fr-CA".to_owned()]),
            "fr".to_owned()
        );
        assert_eq!(
            resolve_catalog_locale(Language::Other, &["tlh".to_owned(), "pt_BR".to_owned()]),
            "pt-BR".to_owned()
        );
        assert_eq!(
            resolve_catalog_locale(
                Language::System,
                &["zh-Hant-TW".to_owned(), "de-DE".to_owned()]
            ),
            "de".to_owned()
        );
        assert_eq!(
            resolve_catalog_locale(Language::System, &["en-US-u-nu-latn".to_owned()]),
            "en".to_owned()
        );
    }

    #[test]
    fn catalog_uses_existing_translations_and_falls_back_to_english() {
        assert_eq!(text_in("de", "Settings"), "Einstellungen");
        assert_eq!(
            text_in("de", "A source string that is not in the catalog"),
            "A source string that is not in the catalog"
        );
        assert_eq!(key_in("de", "3289313a9cc92802"), "Fertig");
        assert_eq!(text_in("en", "Settings"), "Settings");
    }
}
