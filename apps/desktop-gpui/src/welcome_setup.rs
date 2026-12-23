//! The Welcome page's provider onboarding and phone-pairing model.
//!
//! Mirrors `welcomePage.logic.ts` and `welcomeSetup.logic.ts` for the providers the native
//! surface can guide, and builds the same RPC payloads the Providers tab uses. The view owns
//! transport and rendering; nothing here opens a browser or touches an account.

use crate::providers::InstanceRow;
use crate::settings_providers::{
    self, AuthCredentialField, AuthInteraction, AuthState, InstallState,
};
use serde_json::{Map, Value, json};

pub const FIRST_CLASS_DRIVERS: [&str; 3] = ["claudeAgent", "codex", "antigravity"];

pub fn is_first_class(driver: &str) -> bool {
    FIRST_CLASS_DRIVERS.contains(&driver)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Wait,
    TurnOn,
    Install,
    TerminalInstall,
    SignIn,
    TerminalSignIn,
    Done,
}

/// The slice of `ServerProvider` plus its saved instance the Welcome page reads.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Provider {
    pub id: String,
    pub driver: String,
    pub name: String,
    pub enabled: bool,
    pub installed: bool,
    pub status: String,
    pub auth_status: String,
    pub auth_kind: Option<String>,
    pub version: Option<String>,
    pub can_install: bool,
    pub can_authenticate: bool,
    pub has_setup: bool,
    pub broken: bool,
    pub managed_codex: bool,
}

impl Provider {
    pub fn from_instance(instance: &InstanceRow, settings: &Value) -> Self {
        let setup = instance.setup.as_ref();
        let name = if instance.mark.display_name.trim().is_empty() {
            crate::providers::driver_label(&instance.driver)
        } else {
            instance.mark.display_name.clone()
        };
        let managed_codex = instance.driver == "codex"
            && settings
                .get("providerInstances")
                .and_then(|instances| instances.get(&instance.id))
                .and_then(|stored| stored.get("config"))
                .and_then(|config| config.get("setupMode"))
                .and_then(Value::as_str)
                == Some("managed");
        Self {
            id: instance.id.clone(),
            driver: instance.driver.clone(),
            name,
            enabled: instance.enabled,
            installed: instance.installed,
            status: instance.status.clone(),
            auth_status: instance.auth.status.clone(),
            auth_kind: instance.auth.kind.clone(),
            version: instance.version.clone(),
            can_install: setup.is_some_and(|setup| setup.can_install),
            can_authenticate: setup.is_some_and(|setup| setup.can_authenticate),
            has_setup: setup.is_some(),
            broken: instance.installed
                && instance
                    .compatibility_advisory
                    .as_ref()
                    .is_some_and(|advisory| advisory.status == "broken"),
            managed_codex,
        }
    }

    pub fn guided(&self) -> bool {
        is_first_class(&self.driver)
    }

    pub fn phase(&self) -> Phase {
        if !self.enabled || self.status == "disabled" {
            return Phase::TurnOn;
        }
        if !self.installed {
            if self.status == "warning" && self.auth_status == "unknown" {
                return Phase::Wait;
            }
            if self.managed_codex && self.status != "ready" && self.auth_status != "authenticated" {
                return Phase::TurnOn;
            }
            if !self.has_setup {
                return Phase::TerminalInstall;
            }
            return if self.can_install {
                Phase::Install
            } else {
                Phase::Done
            };
        }
        if self.managed_codex && self.status != "ready" && self.auth_status != "authenticated" {
            return Phase::TurnOn;
        }
        if self.broken {
            return Phase::Done;
        }
        let needs_sign_in = self.auth_status == "unauthenticated"
            || (self.status != "ready" && self.auth_status != "authenticated");
        if needs_sign_in {
            if self.managed_codex {
                return Phase::Done;
            }
            return if self.can_authenticate {
                Phase::SignIn
            } else {
                Phase::TerminalSignIn
            };
        }
        if self.status == "ready" {
            Phase::Done
        } else {
            Phase::Done
        }
    }

    pub fn needs_setup(&self) -> bool {
        self.phase() != Phase::Done
    }

    pub fn uses_credentials(&self) -> bool {
        self.driver == "antigravity"
            && matches!(
                self.auth_kind.as_deref(),
                Some("gemini-api-key" | "agent-platform")
            )
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Marks {
    pub opened: bool,
    pub copied: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Step {
    Install,
    TerminalInstall,
    TerminalSignIn,
    SignIn {
        status: SignInStatus,
        message: Option<String>,
    },
    OpenPage {
        url: String,
        host: String,
    },
    PasteCode {
        host: String,
        interaction_id: Option<String>,
        fields: Vec<AuthCredentialField>,
    },
    CopyCode {
        code: String,
    },
    EnterCode {
        url: String,
        host: String,
    },
    Credentials {
        interaction_id: String,
        fields: Vec<AuthCredentialField>,
    },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SignInStatus {
    Idle,
    Starting,
    Verifying,
    Failed,
    Stopped,
}

pub fn host_of(url: &str) -> String {
    url::Url::parse(url)
        .ok()
        .and_then(|url| {
            url.host_str()
                .map(|host| host.trim_start_matches("www.").to_owned())
        })
        .unwrap_or_else(|| "the sign-in page".to_owned())
}

pub fn auth_steps(auth: Option<&AuthState>) -> Vec<Step> {
    let Some(auth) = auth.filter(|auth| auth.active()) else {
        let (status, message) = match auth.map(|auth| auth.phase.as_str()) {
            Some("failed") => (
                SignInStatus::Failed,
                auth.and_then(|auth| auth.message.clone()),
            ),
            Some("cancelled") => (SignInStatus::Stopped, None),
            _ => (SignInStatus::Idle, None),
        };
        return vec![Step::SignIn { status, message }];
    };
    match auth.interaction.as_ref() {
        Some(AuthInteraction::Browser {
            url,
            accepts_callback,
            ..
        }) => {
            let host = host_of(url);
            let mut steps = vec![Step::OpenPage {
                url: url.clone(),
                host: host.clone(),
            }];
            if *accepts_callback == Some(true) {
                steps.push(Step::PasteCode {
                    host,
                    interaction_id: None,
                    fields: Vec::new(),
                });
            }
            steps
        }
        Some(AuthInteraction::DeviceCode { url, user_code, .. }) => vec![
            Step::CopyCode {
                code: user_code.clone(),
            },
            Step::EnterCode {
                url: url.clone(),
                host: host_of(url),
            },
        ],
        Some(AuthInteraction::Credentials { id, fields }) => {
            if let Some(url) = auth.authorization_url.as_deref() {
                let host = host_of(url);
                vec![
                    Step::OpenPage {
                        url: url.to_owned(),
                        host: host.clone(),
                    },
                    Step::PasteCode {
                        host,
                        interaction_id: Some(id.clone()),
                        fields: fields.clone(),
                    },
                ]
            } else {
                vec![Step::Credentials {
                    interaction_id: id.clone(),
                    fields: fields.clone(),
                }]
            }
        }
        Some(AuthInteraction::Terminal { .. }) => vec![Step::TerminalSignIn],
        None => vec![Step::SignIn {
            status: if auth.phase == "verifying" {
                SignInStatus::Verifying
            } else {
                SignInStatus::Starting
            },
            message: None,
        }],
    }
}

/// `agentSetupSteps`: the numbered list and the index of the current step.
pub fn steps(provider: &Provider, auth: Option<&AuthState>, marks: Marks) -> (Vec<Step>, usize) {
    let phase = provider.phase();
    let installing = matches!(
        phase,
        Phase::Wait | Phase::TurnOn | Phase::Install | Phase::TerminalInstall
    );
    let install = if phase == Phase::TerminalInstall {
        Step::TerminalInstall
    } else {
        Step::Install
    };
    let sign_in = if phase == Phase::TerminalSignIn || (installing && !provider.can_authenticate) {
        vec![Step::TerminalSignIn]
    } else {
        auth_steps(auth)
    };
    let mut steps = vec![install];
    steps.extend(sign_in);
    if phase == Phase::Done {
        let current = steps.len();
        return (steps, current);
    }
    if installing {
        return (steps, 0);
    }
    let advanced = steps.get(2).is_some()
        && matches!(
            (steps.get(1), marks),
            (Some(Step::OpenPage { .. }), Marks { opened: true, .. })
                | (Some(Step::CopyCode { .. }), Marks { copied: true, .. })
        );
    (steps, if advanced { 2 } else { 1 })
}

fn stored_instance(settings: &Value, id: &str, driver: &str) -> Value {
    settings_providers::base_instance(settings, id, driver)
}

fn turned_on(instance: &mut Value) {
    instance["enabled"] = json!(true);
    if instance["config"].get("enabled").and_then(Value::as_bool) == Some(false) {
        instance["config"]["enabled"] = json!(true);
    }
}

/// `turnedOnInstance`: enable without changing how the provider is set up.
pub fn turn_on_payload(settings: &Value, id: &str, driver: &str) -> Value {
    let mut instance = stored_instance(settings, id, driver);
    turned_on(&mut instance);
    settings_providers::upsert_payload(id, &instance)
}

/// `setUpInstance`: enable and move a managed ChatGPT profile to the CLI, like Welcome.
pub fn set_up_payload(settings: &Value, id: &str, driver: &str) -> Value {
    let mut instance = stored_instance(settings, id, driver);
    turned_on(&mut instance);
    if driver == "codex"
        && instance["config"].get("setupMode").and_then(Value::as_str) == Some("managed")
    {
        instance["config"]["setupMode"] = json!("existing");
    }
    settings_providers::upsert_payload(id, &instance)
}

pub fn auth_subscribe_payload(instance_id: &str) -> Value {
    json!({ "instanceId": instance_id })
}

pub fn auth_start_payload(instance_id: &str, method_id: Option<&str>) -> Value {
    let mut payload = json!({ "instanceId": instance_id, "callbackMode": "server" });
    if let Some(method) = method_id.filter(|method| !method.is_empty()) {
        payload["methodId"] = json!(method);
    }
    payload
}

pub fn auth_accept_payload(instance_id: &str, flow_id: &str, interaction_id: &str) -> Value {
    json!({
        "instanceId": instance_id,
        "flowId": flow_id,
        "interactionId": interaction_id,
        "response": { "type": "browser", "action": "accept" },
    })
}

pub fn auth_credentials_payload(
    instance_id: &str,
    flow_id: &str,
    interaction_id: &str,
    values: &Map<String, Value>,
) -> Value {
    json!({
        "instanceId": instance_id,
        "flowId": flow_id,
        "interactionId": interaction_id,
        "response": { "type": "credentials", "values": values },
    })
}

pub fn auth_complete_payload(instance_id: &str, flow_id: &str, callback_url: &str) -> Value {
    json!({
        "instanceId": instance_id,
        "flowId": flow_id,
        "callbackUrl": callback_url,
    })
}

pub fn auth_cancel_payload(instance_id: &str, flow_id: &str) -> Value {
    json!({ "instanceId": instance_id, "flowId": flow_id })
}

pub fn install_start_payload(instance_id: &str) -> Value {
    json!({ "instanceId": instance_id })
}

pub fn install_cancel_payload(instance_id: &str, operation_id: &str) -> Value {
    json!({ "instanceId": instance_id, "operationId": operation_id })
}

pub fn install_running(state: &InstallState) -> bool {
    matches!(
        state.phase.as_str(),
        "downloading" | "extracting" | "verifying"
    )
}

pub fn install_succeeded(state: &InstallState) -> bool {
    matches!(state.phase.as_str(), "succeeded" | "idle")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::providers::{Auth, CompatibilityAdvisory, Mark, Setup};
    use serde_json::json;

    fn provider(driver: &str) -> Provider {
        Provider {
            id: driver.to_owned(),
            driver: driver.to_owned(),
            name: driver.to_owned(),
            enabled: true,
            installed: true,
            status: "ready".to_owned(),
            auth_status: "authenticated".to_owned(),
            auth_kind: None,
            version: Some("1.0.0".to_owned()),
            can_install: true,
            can_authenticate: true,
            has_setup: true,
            broken: false,
            managed_codex: false,
        }
    }

    fn instance(driver: &str) -> InstanceRow {
        InstanceRow {
            id: driver.to_owned(),
            driver: driver.to_owned(),
            mark: Mark {
                driver: driver.to_owned(),
                display_name: driver.to_owned(),
                badge: None,
            },
            enabled: true,
            installed: false,
            status: "warning".to_owned(),
            message: None,
            auth: Auth {
                status: "unauthenticated".to_owned(),
                ..Default::default()
            },
            checked_at: None,
            version: None,
            installed_version: None,
            badge_label: None,
            setup: Some(Setup {
                can_authenticate: true,
                can_install: true,
                documentation_url: None,
            }),
            native_sessions: None,
            configurable_providers: false,
            update_state: None,
            unavailable_reason: None,
            version_advisory: None,
            compatibility_advisory: Some(CompatibilityAdvisory::default()),
            runtime_paths: None,
            models: Vec::new(),
        }
    }

    #[test]
    fn phases_follow_the_web_readiness_rules() {
        let mut row = instance("codex");
        row.enabled = false;
        assert_eq!(
            Provider::from_instance(&row, &json!({})).phase(),
            Phase::TurnOn
        );

        let mut row = instance("codex");
        row.auth.status = "unknown".to_owned();
        assert_eq!(
            Provider::from_instance(&row, &json!({})).phase(),
            Phase::Wait
        );

        let mut row = instance("claudeAgent");
        row.status = "error".to_owned();
        assert_eq!(
            Provider::from_instance(&row, &json!({})).phase(),
            Phase::Install
        );

        let mut row = instance("claudeAgent");
        row.installed = true;
        assert_eq!(
            Provider::from_instance(&row, &json!({})).phase(),
            Phase::SignIn
        );

        let mut row = instance("claudeAgent");
        row.installed = true;
        row.status = "ready".to_owned();
        row.auth.status = "authenticated".to_owned();
        assert_eq!(
            Provider::from_instance(&row, &json!({})).phase(),
            Phase::Done
        );

        let mut row = instance("codex");
        row.installed = true;
        row.status = "error".to_owned();
        let settings =
            json!({"providerInstances": {"codex": {"config": {"setupMode": "managed"}}}});
        assert_eq!(
            Provider::from_instance(&row, &settings).phase(),
            Phase::TurnOn
        );

        let mut row = instance("claudeAgent");
        row.installed = true;
        row.status = "error".to_owned();
        row.compatibility_advisory = Some(CompatibilityAdvisory {
            status: "broken".to_owned(),
            ..Default::default()
        });
        assert_eq!(
            Provider::from_instance(&row, &json!({})).phase(),
            Phase::Done
        );
    }

    #[test]
    fn steps_cover_browser_device_and_credentials_sign_in() {
        let mut row = provider("claudeAgent");
        row.installed = false;
        row.status = "error".to_owned();
        row.auth_status = "unauthenticated".to_owned();
        let (step_list, current) = steps(&row, None, Marks::default());
        assert_eq!(current, 0);
        assert_eq!(step_list[0], Step::Install);

        row.installed = true;
        row.status = "warning".to_owned();
        let auth = AuthState {
            phase: "waiting".to_owned(),
            flow_id: Some("flow-1".to_owned()),
            interaction: Some(AuthInteraction::Browser {
                id: "i-1".to_owned(),
                url: "https://claude.ai/oauth".to_owned(),
                requires_consent: true,
                accepts_callback: Some(true),
            }),
            ..Default::default()
        };
        let (step_list, current) = steps(&row, Some(&auth), Marks::default());
        assert_eq!(current, 1);
        assert_eq!(
            step_list[1],
            Step::OpenPage {
                url: "https://claude.ai/oauth".to_owned(),
                host: "claude.ai".to_owned(),
            }
        );
        assert!(matches!(step_list[2], Step::PasteCode { .. }));
        let (_, current) = steps(
            &row,
            Some(&auth),
            Marks {
                opened: true,
                copied: false,
            },
        );
        assert_eq!(current, 2);

        let device = AuthState {
            phase: "waiting".to_owned(),
            flow_id: Some("flow-2".to_owned()),
            interaction: Some(AuthInteraction::DeviceCode {
                id: "i-2".to_owned(),
                url: "https://auth.example.com/device".to_owned(),
                user_code: "ABCD-1234".to_owned(),
            }),
            ..Default::default()
        };
        let (step_list, _) = steps(&row, Some(&device), Marks::default());
        assert!(matches!(step_list[1], Step::CopyCode { .. }));
        assert!(matches!(step_list[2], Step::EnterCode { .. }));

        let credentials = AuthState {
            phase: "waiting".to_owned(),
            flow_id: Some("flow-3".to_owned()),
            interaction: Some(AuthInteraction::Credentials {
                id: "i-3".to_owned(),
                fields: vec![AuthCredentialField {
                    name: "apiKey".to_owned(),
                    label: "API key".to_owned(),
                    secret: true,
                }],
            }),
            ..Default::default()
        };
        let (step_list, _) = steps(&row, Some(&credentials), Marks::default());
        assert!(matches!(step_list[1], Step::Credentials { .. }));
    }

    #[test]
    fn payloads_match_the_provider_flows() {
        let settings = json!({
            "providerInstances": {
                "codex": {"driver": "codex", "enabled": false, "config": {"setupMode": "managed", "enabled": false}}
            }
        });
        let turn_on = turn_on_payload(&settings, "codex", "codex");
        assert_eq!(turn_on["providerInstanceMutation"]["operation"], "upsert");
        assert_eq!(
            turn_on["providerInstanceMutation"]["instance"]["enabled"],
            true
        );
        assert_eq!(
            turn_on["providerInstanceMutation"]["instance"]["config"]["setupMode"],
            "managed"
        );
        assert_eq!(
            turn_on["providerInstanceMutation"]["instance"]["config"]["enabled"],
            true
        );
        let set_up = set_up_payload(&settings, "codex", "codex");
        assert_eq!(
            set_up["providerInstanceMutation"]["instance"]["config"]["setupMode"],
            "existing"
        );
        assert_eq!(
            auth_start_payload("codex", Some("api-key")),
            json!({"instanceId": "codex", "callbackMode": "server", "methodId": "api-key"})
        );
        assert_eq!(
            auth_cancel_payload("codex", "flow-1"),
            json!({"instanceId": "codex", "flowId": "flow-1"})
        );
        assert_eq!(
            install_cancel_payload("codex", "op-1"),
            json!({"instanceId": "codex", "operationId": "op-1"})
        );
    }
}
