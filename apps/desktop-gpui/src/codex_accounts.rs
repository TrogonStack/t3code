//! Codex's managed ChatGPT account model, kept separate from the generic provider setup rows.
//!
//! The wire shapes mirror `ChatGptReconnectProfile` and `ChatGptTransferredProfile`. Transferred
//! credentials are held only long enough to hand them to the selected environment's RPC.

use crate::settings_providers::{AuthMethod, InstallState};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

pub const CHATGPT_METHOD_ID: &str = "chatgpt";
pub const CHATGPT_CHANGE_ACCOUNT_METHOD_ID: &str = "chatgpt-change-account";
pub const CHATGPT_PROFILE_PREFIX: &str = "chatgpt-profile:";

#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptReconnectProfile {
    pub client_id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub subject: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub redirect_uri: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connection_label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing_enabled: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub id_token_hint: Option<String>,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptTransferredProfile {
    pub registration: ChatGptReconnectProfile,
    pub credentials: ChatGptCredentials,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ChatGptCredentials {
    pub client_id: String,
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub id_token: String,
    pub issuer: String,
    pub expires_at: f64,
    pub earliest_refresh_at: Option<f64>,
    pub scopes: Vec<String>,
    pub subject: String,
    pub email: Option<String>,
}

#[derive(Clone, PartialEq, Deserialize)]
#[serde(tag = "phase", rename_all = "camelCase")]
pub enum ChatGptHandoffState {
    Auth {
        state: crate::settings_providers::AuthState,
    },
    Finished {
        profile: ChatGptTransferredProfile,
    },
}

/// The managed instance `AddCodexAccountDialog.tsx` creates.
pub fn managed_instance(name: &str) -> Value {
    json!({
        "driver": "codex",
        "displayName": format!("ChatGPT - {}", name.trim()),
        "enabled": true,
        "config": {"enabled": true, "setupMode": "managed"},
    })
}

pub fn is_managed(instance: &Value) -> bool {
    instance["config"]["setupMode"].as_str() == Some("managed")
}

pub fn profiles(methods: &[AuthMethod]) -> Vec<&AuthMethod> {
    methods
        .iter()
        .filter(|method| method.id.starts_with(CHATGPT_PROFILE_PREFIX))
        .collect()
}

pub fn has_saved_account(methods: &[AuthMethod]) -> bool {
    methods
        .iter()
        .any(|method| method.id.starts_with(CHATGPT_PROFILE_PREFIX))
}

pub fn reconnect_email(methods: &[AuthMethod]) -> Option<&str> {
    methods
        .iter()
        .find(|method| method.id == CHATGPT_METHOD_ID)
        .and_then(|method| method.account_email.as_deref())
}

pub fn account_email<'a>(methods: &'a [AuthMethod], method_id: &str) -> Option<&'a str> {
    methods
        .iter()
        .find(|method| method.id == method_id)
        .and_then(|method| method.account_email.as_deref())
}

pub fn picker_method_id(methods: &[AuthMethod], selection: Option<&str>) -> String {
    if selection == Some(CHATGPT_CHANGE_ACCOUNT_METHOD_ID) {
        return CHATGPT_CHANGE_ACCOUNT_METHOD_ID.to_owned();
    }
    if let Some(selected) = selection
        && methods.iter().any(|method| method.id == selected)
    {
        return selected.to_owned();
    }
    profiles(methods)
        .first()
        .map(|method| method.id.clone())
        .unwrap_or_else(|| CHATGPT_CHANGE_ACCOUNT_METHOD_ID.to_owned())
}

/// `updateAvailable` in `CodexSetupSection.tsx`.
pub fn update_available(install: &InstallState) -> bool {
    install.installed_version.is_some()
        && install.source.as_deref() != Some("local")
        && install.version.is_some()
        && install.version != install.installed_version
}

#[cfg(test)]
mod tests {
    use super::*;

    fn method(id: &str, email: Option<&str>, can_remove: bool) -> AuthMethod {
        AuthMethod {
            id: id.to_owned(),
            name: id.to_owned(),
            account_email: email.map(str::to_owned),
            description: None,
            can_remove,
        }
    }

    #[test]
    fn managed_instances_match_the_web_account_dialog() {
        let instance = managed_instance("  Work  ");
        assert_eq!(instance["driver"], "codex");
        assert_eq!(instance["displayName"], "ChatGPT - Work");
        assert_eq!(instance["enabled"], true);
        assert_eq!(instance["config"]["setupMode"], "managed");
        assert!(is_managed(&instance));
    }

    #[test]
    fn picker_defaults_to_a_saved_profile_and_keeps_explicit_choices() {
        let methods = vec![
            method(CHATGPT_METHOD_ID, Some("current-account"), false),
            method("chatgpt-profile:one", Some("profile-one"), true),
            method("chatgpt-profile:two", None, false),
        ];
        assert!(has_saved_account(&methods));
        assert_eq!(reconnect_email(&methods), Some("current-account"));
        assert_eq!(
            account_email(&methods, "chatgpt-profile:one"),
            Some("profile-one")
        );
        assert_eq!(picker_method_id(&methods, None), "chatgpt-profile:one");
        assert_eq!(
            picker_method_id(&methods, Some(CHATGPT_CHANGE_ACCOUNT_METHOD_ID)),
            CHATGPT_CHANGE_ACCOUNT_METHOD_ID
        );
        assert_eq!(
            picker_method_id(&methods, Some("chatgpt-profile:two")),
            "chatgpt-profile:two"
        );
        assert_eq!(
            picker_method_id(&methods, Some("missing")),
            "chatgpt-profile:one"
        );
        assert_eq!(profiles(&methods).len(), 2);
    }

    #[test]
    fn update_availability_follows_the_managed_install_state() {
        let mut install = InstallState {
            version: Some("2.0.0".to_owned()),
            installed_version: Some("1.0.0".to_owned()),
            source: Some("managed".to_owned()),
            ..InstallState::default()
        };
        assert!(update_available(&install));
        install.source = Some("local".to_owned());
        assert!(!update_available(&install));
        install.source = Some("managed".to_owned());
        install.installed_version = None;
        assert!(!update_available(&install));
        install.installed_version = Some("2.0.0".to_owned());
        assert!(!update_available(&install));
    }

    #[test]
    fn transferred_profiles_round_trip_without_a_debug_representation() {
        let profile: ChatGptTransferredProfile = serde_json::from_value(json!({
            "registration": {"clientId": "oaiapp_test", "email": "test-account"},
            "credentials": {
                "clientId": "oaiapp_test",
                "accessToken": "test-access-token",
                "refreshToken": null,
                "idToken": "test-id-token",
                "issuer": "https://auth.openai.com",
                "expiresAt": 1.0,
                "earliestRefreshAt": null,
                "scopes": ["openid"],
                "subject": "subject",
                "email": "test-account"
            }
        }))
        .expect("profile");
        let encoded = serde_json::to_value(&profile).expect("serialize");
        assert_eq!(encoded["registration"]["clientId"], "oaiapp_test");
        assert_eq!(encoded["credentials"]["accessToken"], "test-access-token");
    }
}
