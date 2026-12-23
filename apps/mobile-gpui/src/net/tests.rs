use super::*;
use tokio::io::DuplexStream;
use tokio_tungstenite::{WebSocketStream, tungstenite::protocol::Role};

async fn request(peer: &mut WebSocketStream<DuplexStream>, tag: &str) -> Value {
    loop {
        let frame = peer.next().await.unwrap().unwrap();
        let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        if value["_tag"] == "Request" {
            assert_eq!(value["tag"], tag);
            return value;
        }
    }
}

async fn reply(peer: &mut WebSocketStream<DuplexStream>, request: &Value, value: Value) {
    let frame =
        json!({"_tag":"Exit","requestId":request["id"],"exit":{"_tag":"Success","value":value}});
    peer.send(Message::text(frame.to_string())).await.unwrap();
}

async fn socket_pair(
    access: Access,
) -> (
    WebSocketStream<DuplexStream>,
    Sender<Command>,
    Receiver<(Owner, Update)>,
    tokio::task::JoinHandle<Ended>,
) {
    let (a, b) = tokio::io::duplex(16384);
    let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
    let peer = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (tx, cmds) = async_channel::unbounded();
    let (updates, rx) = async_channel::unbounded();
    let mut link = Link {
        owner: 4,
        cmds,
        updates,
        selected: None,
    };
    let task =
        tokio::spawn(
            async move { serve(client, &mut link, access, "https://test.invalid", "").await },
        );
    (peer, tx, rx, task)
}

#[tokio::test]
async fn scoped_socket_confirms_writes_and_ignores_old_connection_commands() {
    let (mut peer, tx, rx, task) = socket_pair(Access {
        epoch: 2,
        read: true,
        operate: true,
        diagnostics: false,
        settings_write: true,
        providers_manage: false,
        access_write: false,
        terminal_read: false,
        terminal_operate: false,
        preview_operate: false,
        files_read: false,
        files_write: false,
        git_write: false,
    })
    .await;
    tokio::time::timeout(Duration::from_secs(3),async {
        let shell = request(&mut peer, "orchestration.subscribeShell").await;
        let config = request(&mut peer,"server.getConfig").await;
        let snapshot = json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Project"}],
            "threads":[{"id":"t","projectId":"p","title":"Thread","activeRunId":"active"}]}});
        let chunk = json!({"_tag":"Chunk","requestId":shell["id"],"values":[snapshot]});
        peer.send(Message::text(chunk.to_string())).await.unwrap();
        assert!(matches!(rx.recv().await,Ok((4, Update::Threads(..)))));
        reply(&mut peer,&config,json!({"shellOlderSettled":true,
            "managedPolicy":{"limits":{"maxRuntimeMode":"auto"}},
            "settings":{"autoResumeLimitedThreads":false,"projectSettingsOverrides":{"p":{"defaultThreadEnvMode":"worktree","defaultRuntimeMode":"auto"}}},"providers":[{
            "instanceId":"example","status":"ready","enabled":true,"models":[{"slug":"model"}],
            "supportedRuntimeModes":["approval-required","auto","full-access"]
        }]})).await;
        let (4,Update::Models(models,Some(info))) = rx.recv().await.unwrap() else {panic!("models")};
        for epoch in [1,2] {
            tx.try_send(Command::ThreadSetting{epoch, change:crate::thread_controls::Change{
                key: crate::thread_controls::Key::Resume, value:json!(true)
            }}).unwrap();
        }
        assert!(matches!(rx.recv().await,Ok((4,Update::SettingSaved(false)))));
        let write = request(&mut peer,"server.updateSettings").await;
        assert_eq!(write["payload"],json!({"patch":{"autoResumeLimitedThreads":true}}));
        reply(&mut peer,&write,json!({})).await;
        assert!(matches!(rx.recv().await,Ok((4,Update::SettingSaved(true)))));
        tx.try_send(Command::ResetCredit {
            epoch: 2, request: 1,
            input: ResetCreditInput::Instance { instance_id: "example".into(), credit_id: None },
        }).unwrap();
        assert!(matches!(rx.recv().await, Ok((4,Update::ResetCredit { request:1, result:Err(_) }))));
        let mut options=info.threads.launch_options("p",&models[0]);
        options.base_branch=Some("main".into());
        for denied in ["full-access","auto-accept-edits"] {
            tx.try_send(Command::Send{epoch:2,destination:Destination::New{ticket:None,
                project:"p".into(),model:models[0].clone(),files:vec![],
                options:Box::new(compose::LaunchOptions{runtime:denied.into(),..options.clone()})
            },text:"invalid".into()}).unwrap();
            assert!(matches!(rx.recv().await,Ok((4,Update::Sent(Err(_))))));
        }
        for epoch in [1,2] {
            tx.try_send(Command::Send{epoch,destination:Destination::New{ticket:None,project:"p".into(),model:models[0].clone(),options:Box::new(options.clone()),files:vec![]},text:format!("message {epoch}")}).unwrap();
        }
        let launch = request(&mut peer,"orchestration.launchThread").await;
        assert_eq!(launch["payload"]["initialMessage"]["text"], "message 2");
        assert_eq!(launch["payload"]["runtimeMode"],"auto");
        assert_eq!(launch["payload"]["workspaceStrategy"],json!({"type":"worktree","baseRef":"main","startFromOrigin":true}));
        reply(&mut peer,&launch,json!({"threadId":"other"})).await;
        assert!(matches!(rx.recv().await,Ok((4,Update::Sent(Err(_))))));
        tx.try_send(Command::Search{generation:9,query:"find".into(),projects:Some(vec!["p".into(),"q".into()])}).unwrap();
        let search = request(&mut peer,"orchestration.searchThreads").await;
        assert_eq!(search["payload"]["projectIds"], json!(["p", "q"]));
        reply(&mut peer,&search,json!({"matches":[]})).await;
        assert!(matches!(rx.recv().await,Ok((4,Update::Matches(9,Ok(_))))));
        tx.try_send(Command::Open("t".into())).unwrap();
        request(&mut peer,"orchestration.subscribeThread").await;
        assert!(matches!(rx.recv().await,Ok((4,Update::Detail(id,_))) if id=="t"));
        assert!(matches!(rx.recv().await, Ok((4, Update::Notices(id, _))) if id == "t"));
        for (epoch,id) in [(1,"t"),(2,"wrong"),(2,"t")] {
            tx.try_send(Command::Visit(Visit { epoch,id:id.into(),at:1234,previous:None,opened:true })).unwrap();
        }
        let visit = request(&mut peer,"orchestration.dispatchCommand").await;
        assert_eq!(visit["payload"]["threadId"],"t");
        assert_eq!(visit["payload"]["type"],"thread.visit");
        assert_eq!(visit["payload"]["visitedAt"],"1970-01-01T00:00:01.234Z");
        assert_eq!(visit["payload"]["opened"],true);
        tx.try_send(Command::Send{epoch:2,destination:Destination::Thread("t".into()),text:"follow up".into()}).unwrap();
        let dispatch = request(&mut peer,"orchestration.dispatchCommand").await;
        assert_eq!(dispatch["payload"]["threadId"],"t");
        assert_ne!(dispatch["payload"]["type"], "thread.visit");
        reply(&mut peer,&visit,json!({"sequence":2})).await;
        assert!(matches!(rx.recv().await, Ok((4,Update::Visited(Visit{epoch:2,at:1234,..})))));
        reply(&mut peer,&dispatch,json!({"sequence":3})).await;
        assert!(matches!(rx.recv().await, Ok((4,Update::Sent(Ok(None))))));
        tx.try_send(Command::Send{epoch:2,destination:Destination::Queue("t".into()),text:"queued".into()}).unwrap();
        let queue = request(&mut peer,"orchestration.dispatchCommand").await;
        assert_eq!(queue["payload"]["dispatchMode"],json!({"type":"queue_after_active"}));
        assert!(queue["payload"].get("deliveryIntent").is_none());
        reply(&mut peer,&queue,json!({"sequence":4})).await;
        assert!(matches!(rx.recv().await, Ok((4,Update::Sent(Ok(None))))));
        tx.try_send(usage(11, 2)).unwrap();
        assert!(matches!(rx.recv().await, Ok((4, Update::Usage(11, Err(_))))));
        drop(tx);
        assert!(matches!(task.await.unwrap(),Ended::Closed));
    }).await.unwrap();
}

#[tokio::test]
async fn usage_reset_credit_is_scoped_to_the_confirmed_account_and_keeps_limits_live() {
    let (mut peer, tx, rx, task) = socket_pair(Access {
        epoch: 3,
        read: true,
        providers_manage: true,
        ..Default::default()
    })
    .await;
    tokio::time::timeout(Duration::from_secs(3), async {
        request(&mut peer, "orchestration.subscribeShell").await;
        request(&mut peer, "server.getConfig").await;
        tx.try_send(Command::Limits { generation: 8, epoch: 3, fresh: false }).unwrap();
        let feed = request(&mut peer, "subscribeServerConfig").await;
        let refresh = request(&mut peer, "server.refreshProviders").await;
        let source = ResetCreditInput::Source {
            source_id: "hub".into(),
            account_id: "account".into(),
            credit_id: "next".into(),
        };
        for (epoch, request) in [(2,1), (3,2), (3,3)] {
            tx.try_send(Command::ResetCredit { epoch, request, input: source.clone() }).unwrap();
        }
        for denied in [1,3] {
            assert!(matches!(rx.recv().await, Ok((4, Update::ResetCredit { request, result: Err(_) })) if request == denied));
        }
        let hub = request(&mut peer, "provider.consumeResetCredit").await;
        assert_eq!(hub["payload"], json!({"sourceId":"hub", "accountId":"account", "creditId":"next"}));
        // Source redemption may publish its new limits before the unary result.
        let changed = json!({"_tag":"Chunk","requestId":feed["id"],"values":[
            {"type":"usageLimitSourcesUpdated","payload":{"sources":[]}}
        ]});
        peer.send(Message::text(changed.to_string())).await.unwrap();
        reply(&mut peer, &refresh, json!({"providers":[]})).await;
        reply(&mut peer, &hub, json!({"outcome":"reset","warning":"Check the hub."})).await;
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(8, Ok(provider_limits::Change::Sources(_)))))));
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(8, Ok(provider_limits::Change::Refreshed))))));
        assert!(matches!(rx.recv().await, Ok((4, Update::ResetCredit { request:2, result: Ok(message) })) if message == "Check the hub."));
        let native = |request, credit_id| Command::ResetCredit {
            epoch: 3, request,
            input: ResetCreditInput::Instance { instance_id: "native".into(), credit_id },
        };
        tx.try_send(native(4, Some("weekly".into()))).unwrap();
        let option = request(&mut peer, "provider.consumeResetCredit").await;
        assert_eq!(option["payload"], json!({"instanceId":"native","creditId":"weekly"}));
        reply(&mut peer, &option, json!({"outcome":"alreadyRedeemed"})).await;
        assert!(matches!(rx.recv().await, Ok((4, Update::ResetCredit { request:4, result: Ok(message) })) if message == "That credit was already redeemed."));
        tx.try_send(native(5, None)).unwrap();
        let default = request(&mut peer, "provider.consumeResetCredit").await;
        assert_eq!(default["payload"], json!({"instanceId":"native"}));
        let failure = json!({"_tag":"Exit","requestId":default["id"],"exit":{
            "_tag":"Failure","cause":[{"_tag":"Fail","error":{"message":"The provider did not answer."}}]
        }});
        peer.send(Message::text(failure.to_string())).await.unwrap();
        assert!(matches!(rx.recv().await, Ok((4, Update::ResetCredit { request:5, result: Err(message) })) if message == "The provider did not answer."));
        drop(tx);
        assert!(matches!(task.await.unwrap(), Ended::Closed));
    }).await.unwrap();
}

#[test]
fn usage_reset_permission_respects_explicit_denials_and_the_legacy_scope_boundary() {
    let mut session = json!({"authenticated":true, "scopes":["orchestration:operate"]});
    assert!(may_manage_providers(&session));
    session["auth"] = json!({"serverUpdateScope":"environment:maintain"});
    assert!(!may_manage_providers(&session));
    session["permissions"] = json!(["orchestration:operate"]);
    assert!(!may_manage_providers(&session));
    session["permissions"] = json!(["providers:manage"]);
    assert!(may_manage_providers(&session));
    session["authenticated"] = json!(false);
    assert!(!may_manage_providers(&session));
}

#[tokio::test]
async fn usage_limits_stream_survives_empty_refreshes_and_stops_when_leaving_limits() {
    use provider_limits::Change;
    let (mut peer, tx, rx, task) = socket_pair(Access {
        epoch: 2,
        read: true,
        diagnostics: true,
        ..Access::default()
    })
    .await;
    tokio::time::timeout(Duration::from_secs(3), async {
        request(&mut peer, "orchestration.subscribeShell").await;
        request(&mut peer, "server.getConfig").await;
        for epoch in [1, 2] {
            tx.try_send(Command::Limits { epoch, generation: 12, fresh: false }).unwrap();
        }
        let stream = request(&mut peer, "subscribeServerConfig").await;
        assert_eq!(stream["payload"]["usageLimitSources"], true);
        let initial = request(&mut peer, "server.refreshProviders").await;
        assert_eq!(initial["payload"], json!({"limitsOnly":true,"fresh":false}));
        reply(&mut peer, &initial, json!({"providers":[]})).await;
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(12, Ok(Change::Refreshed))))));
        let chunk = |events: Value| Message::text(json!({
            "_tag":"Chunk","requestId":stream["id"],"values":events
        }).to_string());
        peer.send(chunk(json!([
            {"type":"snapshot","config":{"providers":[{"instanceId":"a","driver":"antigravity","status":"ready"}]}},
            {"type":"settingsUpdated","payload":{"settings":{}}},
            {"type":"usageLimitSourcesUpdated","payload":{"sources":[{"id":"hub","accounts":[
                {"id":"one","driver":"codex","usageLimits":{"windows":[]}}
            ]}]}}
        ]))).await.unwrap();
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(12, Ok(Change::Providers(p))))) if p[0].driver == "antigravity"));
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(12, Ok(Change::Sources(s))))) if s.accounts[0].account.driver == "codex"));
        tx.try_send(Command::Limits { epoch: 2, generation: 12, fresh: true }).unwrap();
        let pull = request(&mut peer, "server.refreshProviders").await;
        assert_eq!(pull["payload"], json!({"limitsOnly":true,"fresh":true}));
        peer.send(chunk(json!([
            {"type":"providerStatuses","payload":{"providers":[]}},
            {"type":"usageLimitSourcesUpdated","payload":{"sources":[]}}
        ]))).await.unwrap();
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(12, Ok(Change::Providers(p))))) if p.is_empty()));
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(12, Ok(Change::Sources(s))))) if s.accounts.is_empty()));
        reply(&mut peer, &pull, json!({"providers":[]})).await;
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(12, Ok(Change::Refreshed))))));
        tx.try_send(usage(13, 2)).unwrap();
        let summary = request(&mut peer, "server.getUsageSummary").await;
        peer.send(chunk(json!([{"type":"providerStatuses","payload":{"providers":[]}}]))).await.unwrap();
        reply(&mut peer, &summary, Value::Null).await;
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(12, Ok(Change::Providers(_)))))));
        assert!(matches!(rx.recv().await, Ok((4, Update::Usage(13, Err(_))))));
        tx.try_send(Command::Usage { generation: 13, epoch: 2, span: None, read: UsageRead::Recent, await_refresh: false }).unwrap();
        expect_interrupt(&mut peer, &stream).await;
        tx.try_send(Command::Limits { epoch: 2, generation: 14, fresh: false }).unwrap();
        let resumed = request(&mut peer, "subscribeServerConfig").await;
        assert_ne!(stream["id"], resumed["id"]);
        assert!(matches!(rx.recv().await, Ok((4, Update::Limits(14, Ok(Change::Refreshed))))));
        tx.try_send(Command::Usage { generation: 14, epoch: 2, span: None, read: UsageRead::Recent, await_refresh: false }).unwrap();
        expect_interrupt(&mut peer, &resumed).await;
        drop(tx);
        assert!(matches!(task.await.unwrap(), Ended::Closed));
    }).await.unwrap();
}

fn usage(generation: u64, epoch: u64) -> Command {
    Command::Usage {
        generation,
        epoch,
        span: Some(usage_data::make_window(
            1,
            86_400_000,
            true,
            &usage_data::Zone::Utc,
        )),
        read: UsageRead::Fresh,
        await_refresh: true,
    }
}

async fn expect_interrupt(peer: &mut WebSocketStream<DuplexStream>, request: &Value) {
    loop {
        let frame = peer.next().await.unwrap().unwrap();
        let value: Value = serde_json::from_str(frame.to_text().unwrap()).unwrap();
        if value["_tag"] != "Ping" && value["_tag"] != "Ack" {
            assert_eq!(
                value,
                json!({"_tag":"Interrupt", "requestId":request["id"]})
            );
            break;
        }
    }
}

#[tokio::test]
async fn usage_only_session_keeps_the_latest_window_and_rejects_stale_commands() {
    let (mut peer, tx, rx, task) = socket_pair(Access {
        epoch: 2,
        diagnostics: true,
        ..Access::default()
    })
    .await;
    tokio::time::timeout(Duration::from_secs(3), async {
        tx.try_send(Command::Limits {
            generation: 1,
            epoch: 2,
            fresh: false,
        })
        .unwrap();
        assert!(matches!(
            rx.recv().await,
            Ok((4, Update::Limits(1, Err(_))))
        ));
        tx.try_send(usage(2, 2)).unwrap();
        let old = request(&mut peer, "server.getUsageSummary").await;
        tx.try_send(usage(3, 2)).unwrap();
        expect_interrupt(&mut peer, &old).await;
        let abandoned = request(&mut peer, "server.getUsageSummary").await;
        tx.try_send(Command::Usage {
            generation: 4,
            epoch: 2,
            span: None,
            read: UsageRead::Recent,
            await_refresh: false,
        })
        .unwrap();
        expect_interrupt(&mut peer, &abandoned).await;
        tx.try_send(usage(5, 2)).unwrap();
        let current = request(&mut peer, "server.getUsageSummary").await;
        assert_eq!(current["payload"]["resolution"], "hour");
        assert_eq!(current["payload"]["awaitRefresh"], true);
        tx.try_send(usage(6, 1)).unwrap();
        reply(&mut peer, &old, Value::Null).await;
        reply(&mut peer, &abandoned, Value::Null).await;
        reply(&mut peer, &current, json!({
            "contractVersion": usage_data::CONTRACT_VERSION,
            "readAt":"1970-01-02T00:00:00Z", "timeZone":"UTC",
            "sinceDay":"1970-01-01","untilDay":"1970-01-02",
            "scanDurationMs":0,"buckets":[],"sources":[],
            "pricing":{"status":"unavailable","source":"fixture","fetchedAt":null,"knownModels":0}
        })).await;
        assert!(matches!(rx.recv().await, Ok((4, Update::Usage(5, Ok(_))))));
        drop(tx);
        assert!(matches!(task.await.unwrap(), Ended::Closed));
    })
    .await
    .unwrap();
}

#[test]
fn usage_timeout_and_failure_are_scoped_and_keep_server_details_private() {
    let now = Instant::now();
    let mut calls = Calls {
        usage: Some(UsageCall {
            request_id: "summary".into(),
            query: UsageQuery::Summary {
                generation: 10,
                hourly: true,
            },
            deadline: now + USAGE_TIMEOUT,
        }),
        ..Calls::default()
    };
    assert!(calls.expire_usage(now).is_none());
    assert!(
        matches!(calls.expire_usage(now + USAGE_TIMEOUT), Some((id, Update::Usage(10, Err(_)))) if id=="summary")
    );
    assert!(calls.complete("summary", Ok(&Value::Null)).is_none());
    calls.reset = Some(ResetCall {
        request_id: "reset".into(),
        request: 8,
        deadline: now + USAGE_TIMEOUT,
    });
    assert!(calls.expire_usage(now).is_none());
    assert!(matches!(calls.expire_usage(now + USAGE_TIMEOUT),
        Some((id, Update::ResetCredit { request: 8, result: Err(_) })) if id == "reset"));
    assert!(
        calls
            .complete("reset", Ok(&json!({"outcome":"reset"})))
            .is_none()
    );
    calls.usage = Some(UsageCall {
        request_id: "limits".into(),
        query: UsageQuery::Limits(11),
        deadline: now + USAGE_TIMEOUT,
    });
    assert!(
        matches!(calls.complete("limits", Err("private data")), Some(Update::Limits(11, Err(message))) if !message.contains("private data"))
    );
    calls.limits = Some(LimitsStream {
        request_id: "subscription".into(),
        generation: 12,
        snapshot_deadline: Some(now + USAGE_TIMEOUT),
    });
    assert!(calls.expire_usage(now).is_none());
    assert!(
        matches!(calls.expire_usage(now + USAGE_TIMEOUT), Some((id, Update::Limits(12, Err(_)))) if id == "subscription")
    );
    assert!(
        calls
            .limits_item(
                4,
                "subscription",
                &json!({"type":"snapshot","config":{"providers":[]}})
            )
            .is_none()
    );
}
