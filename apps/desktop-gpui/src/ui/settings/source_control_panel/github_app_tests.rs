use super::super::github_app::Effect;
use super::*;

const ROW: &str = "github-app-row";
const DETAILS: &str = "settings-source-control-details-github";
const SIGN_IN: &str = "github-app-sign-in";
const SIGN_OUT: &str = "github-app-sign-out";
const CODE: &str = "github-app-device-code";
const CANCEL: &str = "github-app-cancel";
const FAILURE: &str = "github-app-failure";

fn discovery(app_sign_in: bool) -> CallEvent {
    CallEvent::Done(json!({"sourceControlProviders": [{
        "kind": "github",
        "label": "GitHub",
        "status": "available",
        "appSignIn": app_sign_in,
        "auth": {"status": "authenticated", "account": "test-account"}
    }]}))
}

fn device_code() -> CallEvent {
    CallEvent::Done(json!({
        "userCode": "TEST-0000",
        "verificationUri": "https://github.com/login/device",
        "expiresAt": 1_900_000_000_000_u64
    }))
}

fn take_effects(
    panel: &Entity<SourceControlPanel>,
    cx: &mut gpui::VisualTestContext,
) -> Vec<Effect> {
    cx.update(|_, cx| panel.update(cx, |panel, _| panel.github_app.take_effects()))
}

fn answer_empty_trackers(
    panel: &Entity<SourceControlPanel>,
    cx: &mut gpui::VisualTestContext,
    calls: &async_channel::Receiver<Action>,
) {
    let (token, _) = expect_call(calls, Call::IssueTrackersList);
    answer(
        panel,
        cx,
        token,
        CallEvent::Done(json!({"trackers": [], "bindings": {}})),
    );
}

#[gpui::test]
fn github_app_sign_in_copies_cancels_retries_and_preserves_manual_credentials(
    cx: &mut gpui::TestAppContext,
) {
    let linked = "linked-github-app";
    let (sender, calls) = async_channel::unbounded();
    crate::environments::set_sender_for_test(linked, Some(sender));
    let (panel, primary, ref mut cx) = open(
        cx,
        scope(
            vec![
                environment(PRIMARY, "Primary", read_write()),
                environment(linked, "Linked", read_write()),
            ],
            Vec::new(),
        ),
        config(json!({})),
        HashMap::new(),
    );
    let (primary_scan, _) = expect_call(&primary, Call::DiscoverSourceControl);
    answer(&panel, cx, primary_scan, discovery(false));
    answer_empty_trackers(&panel, cx, &primary);
    click(cx, DETAILS);
    assert!(cx.debug_bounds(ROW).is_none());

    set_scope(&panel, cx, None, Some(linked));
    let (config_request, _) = expect_call(&calls, Call::GetConfig);
    let (scan, _) = expect_call(&calls, Call::DiscoverSourceControl);
    let marker = crate::secret_source::stored_literal();
    let settings = |signed_in| {
        let mut sign_ins = json!({"other.example": marker});
        if signed_in {
            sign_ins["github.com"] = marker.clone();
        }
        CallEvent::Done(
            json!({"providers": [], "settings": {"sourceControlHosts": {"github": {
                "signIns": sign_ins,
                "tokens": {"github.com": marker}
            }}}}),
        )
    };
    answer(&panel, cx, config_request, settings(false));
    answer(&panel, cx, scan, discovery(true));
    answer_empty_trackers(&panel, cx, &calls);
    click(cx, DETAILS);
    assert!(cx.debug_bounds(ROW).is_some());
    assert!(
        cx.debug_bounds("settings-source-control-create-token")
            .is_some()
    );

    click(cx, "github-app-add");
    assert_eq!(
        take_effects(&panel, cx),
        [Effect::Open(
            "https://github.com/apps/t3-code-for-github/installations/new".into()
        )]
    );
    click(cx, SIGN_IN);
    let (start, input) = expect_call(&calls, Call::SourceControlSignInStart);
    assert_eq!(input, json!({"provider": "github", "host": "github.com"}));
    answer(&panel, cx, start, device_code());
    let (old_wait, wait_input) = expect_call(&calls, Call::SourceControlSignInWait);
    assert_eq!(wait_input, input);
    assert!(cx.debug_bounds(CODE).is_some());
    click(cx, "github-app-copy");
    click(cx, "github-app-copy-open");
    assert_eq!(
        take_effects(&panel, cx),
        [
            Effect::Copy("TEST-0000".into()),
            Effect::Copy("TEST-0000".into()),
            Effect::Open("https://github.com/login/device".into()),
        ]
    );

    set_scope(&panel, cx, None, Some(PRIMARY));
    let (scan, _) = expect_call(&primary, Call::DiscoverSourceControl);
    answer(&panel, cx, scan, discovery(true));
    click(cx, DETAILS);
    assert!(cx.debug_bounds(CODE).is_none());
    set_scope(&panel, cx, None, Some(linked));
    let (scan, _) = expect_call(&calls, Call::DiscoverSourceControl);
    answer(&panel, cx, scan, discovery(true));
    click(cx, DETAILS);
    assert!(cx.debug_bounds(CODE).is_some());

    click(cx, CANCEL);
    let (cancel, cancel_input) = expect_call(&calls, Call::SourceControlSignInCancel);
    assert_eq!(cancel_input, input);
    assert!(cx.debug_bounds(CODE).is_none());
    answer(&panel, cx, cancel, CallEvent::Done(Value::Null));
    let (config_request, _) = expect_call(&calls, Call::GetConfig);
    let (scan, _) = expect_call(&calls, Call::DiscoverSourceControl);
    answer(&panel, cx, config_request, settings(false));
    answer(&panel, cx, scan, discovery(true));

    click(cx, SIGN_IN);
    let (start, _) = expect_call(&calls, Call::SourceControlSignInStart);
    answer(
        &panel,
        cx,
        start,
        CallEvent::Failed("The server could not start sign-in.".into()),
    );
    assert!(cx.debug_bounds(FAILURE).is_some());
    click(cx, SIGN_IN);
    let (start, _) = expect_call(&calls, Call::SourceControlSignInStart);
    answer(
        &panel,
        cx,
        old_wait,
        CallEvent::Done(json!({"account": "old-attempt"})),
    );
    assert!(calls.is_empty());
    answer(&panel, cx, start, device_code());
    let (wait, _) = expect_call(&calls, Call::SourceControlSignInWait);
    answer(
        &panel,
        cx,
        wait,
        CallEvent::Failed("The code expired.".into()),
    );
    let (config_request, _) = expect_call(&calls, Call::GetConfig);
    let (scan, _) = expect_call(&calls, Call::DiscoverSourceControl);
    answer(&panel, cx, config_request, settings(false));
    answer(&panel, cx, scan, discovery(true));
    assert!(cx.debug_bounds(FAILURE).is_some());
    assert!(cx.debug_bounds(CODE).is_none());

    click(cx, SIGN_IN);
    let (start, _) = expect_call(&calls, Call::SourceControlSignInStart);
    answer(&panel, cx, start, device_code());
    let (wait, _) = expect_call(&calls, Call::SourceControlSignInWait);
    answer(
        &panel,
        cx,
        wait,
        CallEvent::Done(json!({"account": "test-account"})),
    );
    let (config_request, _) = expect_call(&calls, Call::GetConfig);
    let (scan, _) = expect_call(&calls, Call::DiscoverSourceControl);
    answer(&panel, cx, config_request, settings(true));
    answer(&panel, cx, scan, discovery(true));

    click(cx, "github-app-install");
    click(cx, "github-app-manage");
    assert_eq!(
        take_effects(&panel, cx),
        [
            Effect::Open("https://github.com/apps/t3-code-for-github/installations/new".into()),
            Effect::Open("https://github.com/settings/apps/authorizations".into()),
        ]
    );
    click(cx, SIGN_OUT);
    let (sign_out, patch) = expect_call(&calls, Call::UpdateSettings);
    assert_eq!(
        patch,
        json!({"patch": {"sourceControlHosts": {"github": {
            "signIns": {"github.com": "", "other.example": marker}
        }}}})
    );
    answer(&panel, cx, sign_out, CallEvent::Done(json!({})));
    let (scan, _) = expect_call(&calls, Call::DiscoverSourceControl);
    answer(&panel, cx, scan, discovery(true));
    assert!(cx.debug_bounds(SIGN_IN).is_some());
    assert!(cx.debug_bounds(SIGN_OUT).is_none());
    assert!(
        cx.debug_bounds("settings-source-control-github-remove")
            .is_some()
    );
    assert!(primary.is_empty());
    crate::environments::set_sender_for_test(linked, None);
}

#[gpui::test]
fn github_and_host_labels_follow_a_runtime_language_switch(cx: &mut gpui::TestAppContext) {
    let _english = crate::localization::test_locale("en");
    let (panel, primary, ref mut cx) = open(
        cx,
        scope(
            vec![environment(PRIMARY, "Primary", read_write())],
            Vec::new(),
        ),
        config(json!({})),
        HashMap::new(),
    );
    let (scan, _) = expect_call(&primary, Call::DiscoverSourceControl);
    answer(&panel, cx, scan, discovery(true));
    answer_empty_trackers(&panel, cx, &primary);
    click(cx, DETAILS);
    assert!(
        cx.debug_bounds("github-app-sign-in-label-Sign in with GitHub")
            .is_some()
    );
    assert!(
        cx.debug_bounds("create-token-label-Create a token")
            .is_some()
    );

    let _german = crate::localization::test_locale("de");
    cx.update(|_, cx| panel.update(cx, |_, cx| cx.notify()));
    draw(cx);
    assert!(
        cx.debug_bounds("github-app-sign-in-label-Mit GitHub anmelden")
            .is_some()
    );
    assert!(
        cx.debug_bounds("create-token-label-Token erstellen")
            .is_some()
    );
}

#[gpui::test]
fn github_app_sign_in_requires_permission_and_discards_a_revoked_attempt(
    cx: &mut gpui::TestAppContext,
) {
    let read_only = || {
        scope(
            vec![environment(
                PRIMARY,
                "Primary",
                grants(&["orchestration:read"]),
            )],
            Vec::new(),
        )
    };
    let (panel, calls, ref mut cx) = open(cx, read_only(), config(json!({})), HashMap::new());
    let (scan, _) = expect_call(&calls, Call::DiscoverSourceControl);
    answer(&panel, cx, scan, discovery(true));
    answer_empty_trackers(&panel, cx, &calls);
    click(cx, DETAILS);
    click(cx, SIGN_IN);
    assert!(calls.is_empty());
    let scope_bar = cx.update(|_, cx| panel.read(cx).scope.clone());
    cx.update(|_, cx| {
        scope_bar.update(cx, |bar, cx| {
            bar.set_data(
                scope(
                    vec![environment(PRIMARY, "Primary", read_write())],
                    Vec::new(),
                ),
                cx,
            );
        })
    });
    click(cx, SIGN_IN);
    let (start, _) = expect_call(&calls, Call::SourceControlSignInStart);
    cx.update(|_, cx| scope_bar.update(cx, |bar, cx| bar.set_data(read_only(), cx)));
    answer(&panel, cx, start, device_code());
    assert!(calls.is_empty());
    assert!(cx.debug_bounds(CODE).is_none());
    assert!(take_effects(&panel, cx).is_empty());
}
