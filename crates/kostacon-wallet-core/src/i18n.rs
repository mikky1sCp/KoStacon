//! Localization through Fluent (`.ftl`) catalogs. Two languages are shipped:
//! English and Russian. The catalogs contain only simple messages so the local
//! GUI can reuse the same files through `/api/i18n` without a second
//! translation source.

use crate::error::WalletError;
use fluent_bundle::{FluentBundle, FluentResource};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::BTreeMap;
use std::fmt;
use std::str::FromStr;
use unic_langid::LanguageIdentifier;

pub const EN_FTL: &str = include_str!("../locales/en.ftl");
pub const RU_FTL: &str = include_str!("../locales/ru.ftl");
pub const SUPPORTED_LANGUAGES: [&str; 2] = ["en", "ru"];

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Language {
    #[default]
    En,
    Ru,
}

impl Language {
    pub fn code(self) -> &'static str {
        match self {
            Self::En => "en",
            Self::Ru => "ru",
        }
    }

    pub fn from_code(code: &str) -> Result<Self, WalletError> {
        let normalized = code.trim().to_ascii_lowercase();
        let base = normalized
            .split(['-', '_'])
            .next()
            .unwrap_or(normalized.as_str());
        match base {
            "en" => Ok(Self::En),
            "ru" => Ok(Self::Ru),
            other => Err(WalletError::InvalidInput(format!(
                "unsupported language '{other}' (supported: {})",
                SUPPORTED_LANGUAGES.join(", ")
            ))),
        }
    }

    pub fn ftl(self) -> &'static str {
        match self {
            Self::En => EN_FTL,
            Self::Ru => RU_FTL,
        }
    }

    pub fn locale_id(self) -> &'static str {
        match self {
            Self::En => "en-US",
            Self::Ru => "ru-RU",
        }
    }
}

impl fmt::Display for Language {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code())
    }
}

impl FromStr for Language {
    type Err = WalletError;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        Self::from_code(s)
    }
}

/// Parse the simple `key = value` subset used by both catalogs. This parser is
/// intentionally strict so a malformed GUI translation cannot silently fall
/// back to the key name.
pub fn parse_catalog(source: &str) -> Result<BTreeMap<String, String>, WalletError> {
    let mut out = BTreeMap::new();
    for (index, raw_line) in source.lines().enumerate() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let (key, value) = line.split_once('=').ok_or_else(|| {
            WalletError::InvalidInput(format!("catalog line {}: missing '='", index + 1))
        })?;
        let key = key.trim();
        let value = value.trim();
        if key.is_empty()
            || !key.chars().all(|c| {
                c.is_ascii_lowercase() || c.is_ascii_digit() || c == '.' || c == '_' || c == '-'
            })
        {
            return Err(WalletError::InvalidInput(format!(
                "catalog line {}: invalid message key '{key}'",
                index + 1
            )));
        }
        // Fluent identifiers use hyphens. The Rust/JS API uses dotted logical
        // keys (`nav.dashboard`), so normalize hyphens to dots on output.
        let key = key.replace('-', ".");
        if value.is_empty() {
            return Err(WalletError::InvalidInput(format!(
                "catalog line {}: message '{key}' is empty",
                index + 1
            )));
        }
        if out.insert(key.to_string(), value.to_string()).is_some() {
            return Err(WalletError::InvalidInput(format!(
                "catalog line {}: duplicate message '{key}'",
                index + 1
            )));
        }
    }
    Ok(out)
}

/// Return every message of a catalog as a map (used by the local GUI API and
/// by completeness tests).
pub fn catalog(language: Language) -> Result<BTreeMap<String, String>, WalletError> {
    parse_catalog(language.ftl())
}

/// Fluent-backed translator used by the TUI and other Rust layers.
pub struct Translator {
    language: Language,
    bundle: FluentBundle<FluentResource>,
}

impl Translator {
    pub fn new(language: Language) -> Self {
        let bundle = build_bundle(language);
        Self { language, bundle }
    }

    pub fn language(&self) -> Language {
        self.language
    }

    pub fn set_language(&mut self, language: Language) {
        if self.language != language {
            self.language = language;
            self.bundle = build_bundle(language);
        }
    }

    /// Translate `key`. Missing keys return the key itself (visible in tests
    /// and UI, never a panic).
    pub fn t(&self, key: &str) -> String {
        let fluent_id = key.replace('.', "-");
        let Some(message) = self.bundle.get_message(&fluent_id) else {
            return key.to_string();
        };
        let Some(pattern) = message.value() else {
            return key.to_string();
        };
        let mut errors = Vec::new();
        let value: Cow<'_, str> = self.bundle.format_pattern(pattern, None, &mut errors);
        if errors.is_empty() {
            value.into_owned()
        } else {
            key.to_string()
        }
    }

    /// Translate a simple template that may contain `{name}` placeholders. This
    /// small substitution is for UI status lines, not full Fluent syntax.
    pub fn t_with(&self, key: &str, replacements: &[(&str, &str)]) -> String {
        let mut text = self.t(key);
        for (name, value) in replacements {
            text = text.replace(&format!("{{{name}}}"), value);
        }
        text
    }
}

impl fmt::Debug for Translator {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Translator")
            .field("language", &self.language)
            .finish()
    }
}

fn build_bundle(language: Language) -> FluentBundle<FluentResource> {
    let resource =
        FluentResource::try_new(language.ftl().to_string()).unwrap_or_else(|(_, errors)| {
            panic!("embedded {language} Fluent catalog is invalid: {errors:?}")
        });
    let mut bundle =
        FluentBundle::new(vec![LanguageIdentifier::from_str(language.locale_id())
            .expect("embedded locale id is valid")]);
    bundle
        .add_resource(resource)
        .expect("embedded Fluent catalog has no duplicate message IDs");
    bundle
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalogs_are_valid_fluent_and_have_identical_key_sets() {
        let en = catalog(Language::En).unwrap();
        let ru = catalog(Language::Ru).unwrap();
        assert!(!en.is_empty());
        assert_eq!(
            en.keys().collect::<Vec<_>>(),
            ru.keys().collect::<Vec<_>>(),
            "English and Russian catalogs must expose the same keys"
        );
        for language in [Language::En, Language::Ru] {
            // Building the real FluentBundle must not drop any resource or
            // produce duplicate identifiers.
            let translator = Translator::new(language);
            for key in catalog(language).unwrap().keys() {
                let translated = translator.t(key);
                assert_ne!(&translated, key, "Fluent could not format {key}");
                assert!(!translated.is_empty());
            }
            assert_eq!(translator.t("definitely.missing"), "definitely.missing");
        }
    }

    #[test]
    fn translates_and_switches_language() {
        let mut t = Translator::new(Language::En);
        assert_eq!(t.t("nav.dashboard"), "Dashboard");
        assert_eq!(t.language(), Language::En);
        t.set_language(Language::Ru);
        assert_eq!(t.t("nav.dashboard"), "Обзор");
        assert_eq!(t.language(), Language::Ru);
        // Unknown locale tags fall back to the base language.
        assert_eq!(Language::from_code("ru-RU").unwrap(), Language::Ru);
        assert_eq!(Language::from_code("EN_us").unwrap(), Language::En);
        assert!(Language::from_code("de").is_err());
        assert!(Language::from_str("xx").is_err());
    }

    #[test]
    fn substitutes_named_placeholders() {
        let t = Translator::new(Language::En);
        // Keys without placeholders are returned unchanged.
        assert_eq!(t.t_with("help.version", &[("version", "0.5.0")]), "Version");
    }

    #[test]
    fn catalog_parser_rejects_malformed_lines() {
        assert!(parse_catalog("no equals sign").is_err());
        assert!(parse_catalog("= value").is_err());
        assert!(parse_catalog("Bad Key = value").is_err());
        assert!(parse_catalog("key = ").is_err());
        assert!(parse_catalog("key = one\nkey = two").is_err());
        assert!(parse_catalog("# comment\n\nkey = value\n").is_ok());
        let parsed = parse_catalog("a.key = hello = world\n").unwrap();
        assert_eq!(parsed["a.key"], "hello = world");
    }

    #[test]
    fn testnet_warning_is_present_in_both_languages() {
        assert!(Translator::new(Language::En)
            .t("app.testnet")
            .contains("TESTNET"));
        assert!(Translator::new(Language::Ru)
            .t("app.testnet")
            .contains("ТЕСТНЕТ"));
    }
}
