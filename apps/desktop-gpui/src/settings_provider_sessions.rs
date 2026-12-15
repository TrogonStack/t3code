//! The ACP Registry provider's Native sessions and Agent providers controls
//! (`AcpSessionManagementSection.tsx`). Only wire data and draft rules live here; the view and RPC
//! state live in `providers_panel/sessions.rs`.

use serde::Deserialize;
use serde_json::Value;
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct NativeSession {
    pub session_id: String,
    #[serde(default)]
    pub title: Option<String>,
    #[serde(default)]
    pub updated_at: Option<String>,
    #[serde(default)]
    pub imported_thread_id: Option<String>,
    #[serde(default)]
    pub native_history_pending: bool,
}

impl NativeSession {
    pub fn needs_import(&self) -> bool {
        self.imported_thread_id.is_none() || self.native_history_pending
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct SessionPage {
    #[serde(default)]
    pub sessions: Vec<NativeSession>,
    #[serde(default)]
    pub next_cursor: Option<String>,
    #[serde(default)]
    pub long_next_cursor: Option<String>,
}

impl SessionPage {
    pub fn cursor(&self) -> Option<String> {
        self.next_cursor
            .clone()
            .or_else(|| self.long_next_cursor.clone())
    }
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct CurrentProvider {
    pub api_type: String,
    pub base_url: String,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ConfigurableProvider {
    pub provider_id: String,
    #[serde(default)]
    pub supported: Vec<String>,
    #[serde(default)]
    pub required: bool,
    #[serde(default)]
    pub current: Option<CurrentProvider>,
}

#[derive(Clone, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct ProviderList {
    #[serde(default)]
    pub providers: Vec<ConfigurableProvider>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderDraft {
    pub api_type: String,
    pub base_url: String,
    pub headers: String,
}

impl ProviderDraft {
    pub fn for_provider(provider: &ConfigurableProvider) -> Self {
        Self {
            api_type: provider
                .current
                .as_ref()
                .map(|current| current.api_type.clone())
                .or_else(|| provider.supported.first().cloned())
                .unwrap_or_default(),
            base_url: provider
                .current
                .as_ref()
                .map(|current| current.base_url.clone())
                .unwrap_or_default(),
            // Headers are write-only: the list response never carries them.
            headers: String::new(),
        }
    }
}

/// `parseProviderHeaders`: an empty editor means "leave existing headers alone". When present,
/// the value must be a JSON object whose values are all strings.
pub fn parse_headers(text: &str) -> Result<Option<BTreeMap<String, String>>, String> {
    if text.trim().is_empty() {
        return Ok(None);
    }
    let parsed: Value =
        serde_json::from_str(text).map_err(|_| "Headers must be valid JSON.".to_owned())?;
    let Value::Object(object) = parsed else {
        return Err("Headers must be a JSON object with string values.".to_owned());
    };
    if object.len() > 32 {
        return Err("Headers must contain at most 32 entries.".to_owned());
    }
    let mut headers = BTreeMap::new();
    for (name, value) in object {
        if name.trim().is_empty() || name.chars().count() > 128 {
            return Err("Header names must be non-empty and at most 128 characters.".to_owned());
        }
        let Some(value) = value.as_str() else {
            return Err("Headers must be a JSON object with string values.".to_owned());
        };
        if value.chars().count() > 8_192 {
            return Err("Header values must be at most 8192 characters.".to_owned());
        }
        headers.insert(name, value.to_owned());
    }
    Ok(Some(headers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn session_pages_keep_the_long_cursor_fallback_and_import_state() {
        let page: SessionPage = serde_json::from_value(json!({
            "sessions": [
                {
                    "sessionId": "s1",
                    "cwd": "/work/app",
                    "additionalDirectories": [],
                    "title": "Fix the bug",
                    "updatedAt": "2026-12-14T00:00:00Z",
                    "importedThreadId": null
                },
                {
                    "sessionId": "s2",
                    "cwd": "/work/app",
                    "additionalDirectories": [],
                    "title": null,
                    "updatedAt": null,
                    "importedThreadId": "thread-1",
                    "nativeHistoryPending": true
                }
            ],
            "nextCursor": null,
            "longNextCursor": "long-cursor",
            "canLoad": true,
            "canResume": true,
            "canDelete": true
        }))
        .unwrap();
        assert_eq!(page.cursor().as_deref(), Some("long-cursor"));
        assert!(page.sessions[0].needs_import());
        // A missing history copy still needs an import even though a thread already owns it.
        assert!(page.sessions[1].needs_import());
        assert_eq!(page.sessions[0].title.as_deref(), Some("Fix the bug"));
    }

    #[test]
    fn provider_drafts_never_read_back_headers() {
        let providers: ProviderList = serde_json::from_value(json!({
            "providers": [{
                "providerId": "anthropic",
                "supported": ["anthropic", "openai"],
                "required": false,
                "current": {"apiType": "openai", "baseUrl": "https://api.example.com"}
            }]
        }))
        .unwrap();
        let draft = ProviderDraft::for_provider(&providers.providers[0]);
        assert_eq!(draft.api_type, "openai");
        assert_eq!(draft.base_url, "https://api.example.com");
        assert!(draft.headers.is_empty());
    }

    #[test]
    fn headers_are_a_string_object_and_empty_means_unchanged() {
        assert_eq!(parse_headers("  ").unwrap(), None);
        assert_eq!(
            parse_headers(r#"{"Authorization":"Bearer test"}"#).unwrap(),
            Some(BTreeMap::from([(
                "Authorization".to_owned(),
                "Bearer test".to_owned()
            )]))
        );
        assert!(parse_headers("[]").is_err());
        assert!(parse_headers(r#"{"x":1}"#).is_err());
        assert!(parse_headers("not json").is_err());
    }
}
