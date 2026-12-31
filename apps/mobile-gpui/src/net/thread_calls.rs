//! One-shot and streaming calls the thread cards and sheets make, answered on a channel.
use super::*;

pub type Answer = Result<Value, Failure>;

/// Error causes can hold a pairing code or a secret, so only a tagged message is kept.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Failure {
    pub tag: Option<String>,
    pub message: String,
    pub reason: Option<String>,
    /// What the environment calls the machine the error is about.
    pub label: Option<String>,
}

impl Failure {
    pub fn known(&self, tags: &[&str]) -> Option<&str> {
        let tag = self.tag.as_deref()?;
        (tags.contains(&tag) && !self.message.is_empty()).then_some(self.message.as_str())
    }

    pub fn text(&self) -> Option<&str> {
        (!self.message.is_empty()).then_some(self.message.as_str())
    }
}

pub struct Request {
    pub epoch: u64,
    pub method: Method,
    pub payload: Value,
    pub reply: Sender<Answer>,
}

macro_rules! methods {
    ($($name:ident $tag:literal $streaming:literal $seconds:literal,)+) => {
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub enum Method {
            Dispatch,
            /// Asks the environment itself, over HTTP, for a code another machine can link with.
            PairingCode,
            /// Finds the address in `urls` at which this device gets an answer from a machine.
            Reach,
            /// Asks the environment itself, over HTTP, for speech or what it can speak with.
            Voice,
            /// A pass for one stream or picture the page itself fetches.
            MediaTicket,
            /// A way to the environment's localhost pages, open while its answers are received.
            Tunnel,
            $($name,)+
        }

        impl Method {
            fn request(self, rpc: &mut Session, payload: &Value) -> Result<(String, String), String> {
                match self {
                    Self::Dispatch => rpc.request::<rpc::OrchestrationDispatchCommand>(payload),
                    Self::PairingCode | Self::Reach | Self::Voice | Self::MediaTicket | Self::Tunnel => Err(String::new()),
                    $(Self::$name => {
                        struct Call;
                        impl rpc::Method for Call {
                            const TAG: &'static str = $tag;
                            const STREAMING: bool = $streaming;
                            type Payload = Value;
                            type Success = Value;
                        }
                        rpc.request::<Call>(payload)
                    })+
                }
            }

            fn seconds(self) -> Option<u64> {
                match self {
                    Self::Dispatch | Self::PairingCode | Self::Reach | Self::Voice | Self::MediaTicket | Self::Tunnel => Some(30),
                    $(Self::$name => (!$streaming).then_some($seconds),)+
                }
            }
        }
    };
}

methods! {
    AnswerSecret "secrets.answerRequest" false 30,
    AnswerFeedback "agentFeedback.answerRequest" false 60,
    AnswerLink "peerLinks.answerRequest" false 60,
    Link "peerLinks.link" false 60,
    PeerLinks "peerLinks.list" false 20,
    HandoffOptions "threadHandoff.options" false 60,
    HandoffStart "threadHandoff.start" false 120,
    HandoffCancel "threadHandoff.cancel" false 30,
    HandoffAdopt "threadHandoff.adopt" false 30,
    MoveWorkspace "threads.moveWorkspace" false 120,
    ProjectFromThread "projects.createFromThread" false 60,
    Thread "orchestration.subscribeThread" true 0,
    GuestShare "guestShare.create" false 60,
    PathMetadata "filesystem.getMetadata" false 20,
    Browse "filesystem.browse" false 20,
    ChildWork "orchestration.getNativeChildWork" false 60,
    UploadFeedback "provider.uploadFeedback" false 60,
    LinkedThread "peerLinks.subscribeThread" true 0,
    LinkedHistory "peerLinks.threadHistoryPage" false 60,
    LinkedItem "peerLinks.threadItem" false 60,
    LinkNames "peerLinks.names" false 5,
    PairClient "peerLinks.pairClient" false 60,
    TurnItem "orchestration.getTurnItem" false 60,
    AssetAddress "assets.createUrl" false 20,
    AppToolInfo "mcpApps.toolInfo" false 60,
    AppCallTool "mcpApps.callTool" false 600,
    AppReadResource "mcpApps.readResource" false 120,
    AppUpdateContext "mcpApps.updateModelContext" false 60,
    CommandOutput "orchestration.subscribeCommandOutput" true 0,
    PreviewEvents "subscribePreviewEvents" true 0,
    PreviewList "preview.list" false 30,
    PreviewAdjust "preview.adjust" false 30,
    PreviewResize "preview.resize" false 30,
    PreviewClose "preview.close" false 30,
    DeviceState "subscribeDeviceState" true 0,
    DeviceList "device.list" false 60,
    DeviceShutdown "device.shutdown" false 60,
}

#[derive(Default)]
pub(super) struct Calls {
    base: String,
    token: String,
    pending: HashMap<String, (Option<Instant>, Sender<Answer>)>,
}

async fn pairing_code(base: String, token: String, access: Value) -> Answer {
    let unavailable = || Failure {
        tag: Some("PeerPairingCodeError".into()),
        message: "Could not get a pairing code from there. Paste a code from there instead.".into(),
        ..Default::default()
    };
    let minted = tokio::time::timeout(Duration::from_secs(8), async {
        let response = auth::http_client()
            .post(format!("{base}/api/auth/pairing-token"))
            .bearer_auth(token)
            .json(&json!({"label":"T3 Code link","access":access,"purpose":"peer-link"}))
            .send()
            .await
            .ok()?;
        let refused = response.status() == reqwest::StatusCode::FORBIDDEN;
        Some((refused, response.json::<Value>().await.unwrap_or_default()))
    })
    .await;
    match minted {
        Ok(Some((true, _))) => Err(Failure {
            message:
                "Your session there cannot create pairing codes. Paste a code from there instead."
                    .into(),
            ..unavailable()
        }),
        // An older server ignores the purpose and hands out a code that could open the app itself.
        Ok(Some((false, code)))
            if code["purpose"] == "peer-link"
                && code["access"] == access
                && code["credential"].is_string() =>
        {
            Ok(code["credential"].clone())
        }
        _ => Err(unavailable()),
    }
}

async fn reach(asked: Value) -> Answer {
    let machine = asked["environmentId"].as_str().unwrap_or_default();
    let urls = asked["urls"].as_array().into_iter().flatten();
    let probes = urls.filter_map(Value::as_str).map(|url| async move {
        let response = auth::http_client()
            .get(format!(
                "{}/.well-known/t3/environment",
                url.trim_end_matches('/')
            ))
            .timeout(Duration::from_secs(6))
            .send()
            .await
            .ok()?;
        let found = response.json::<Value>().await.ok()?;
        (found["environmentId"] == machine).then_some(url)
    });
    let answers = futures_util::future::join_all(probes).await;
    Ok(json!(answers.into_iter().flatten().next()))
}

async fn media_ticket(base: String, token: String) -> Answer {
    let client = auth::http_client();
    let minted = auth::issue_ws_ticket_for(&client, &base, &token, "media");
    let failed = |message: String| Failure {
        message,
        ..Failure::default()
    };
    match tokio::time::timeout(Duration::from_secs(10), minted).await {
        Ok(ticket) => ticket.map(Value::from).map_err(|e| failed(e.to_string())),
        Err(late) => Err(failed(late.to_string())),
    }
}

impl Calls {
    pub(super) fn new(base: &str, token: &str) -> Self {
        Self {
            base: base.to_owned(),
            token: token.to_owned(),
            pending: HashMap::new(),
        }
    }

    pub(super) fn start(
        &mut self,
        rpc: &mut Session,
        access: Access,
        request: Request,
    ) -> Option<String> {
        if access.epoch != request.epoch || !access.read {
            return None;
        }
        let mut payload = request.payload;
        if request.method == Method::PairingCode {
            let code = pairing_code(
                self.base.clone(),
                self.token.clone(),
                payload["access"].take(),
            );
            tokio::spawn(async move {
                let _ = request.reply.try_send(code.await);
            });
            return None;
        }
        if request.method == Method::Reach {
            tokio::spawn(async move {
                let _ = request.reply.try_send(reach(payload).await);
            });
            return None;
        }
        if request.method == Method::Voice {
            let answer = super::voice::call(self.base.clone(), self.token.clone(), payload);
            tokio::spawn(async move {
                let answer = tokio::select! {
                    answer = answer => answer,
                    () = request.reply.closed() => return,
                };
                let saved = answer
                    .as_ref()
                    .ok()
                    .and_then(Value::as_str)
                    .map(str::to_owned);
                if let (Err(_), Some(path)) = (request.reply.try_send(answer), saved) {
                    let _ = tokio::fs::remove_file(path).await;
                }
            });
            return None;
        }
        if request.method == Method::MediaTicket {
            let ticket = media_ticket(self.base.clone(), self.token.clone());
            tokio::spawn(async move {
                let _ = request.reply.try_send(ticket.await);
            });
            return None;
        }
        if request.method == Method::Tunnel {
            let port = payload["port"]
                .as_u64()
                .and_then(|port| u16::try_from(port).ok());
            tokio::spawn(tunnel::serve(
                self.base.clone(),
                self.token.clone(),
                port.unwrap_or(0),
                request.reply,
            ));
            return None;
        }
        if request.method == Method::Dispatch && payload["commandId"].is_null() {
            payload["commandId"] = json!(compose::new_id().ok()?);
        }
        let (id, frame) = request.method.request(rpc, &payload).ok()?;
        let deadline = request
            .method
            .seconds()
            .map(|seconds| Instant::now() + Duration::from_secs(seconds));
        self.pending.insert(id, (deadline, request.reply));
        Some(frame)
    }

    /// Dropping the sender is the caller's failure, so a late or abandoned call only needs a stop.
    pub(super) fn expire(&mut self, now: Instant) -> Vec<String> {
        self.pending
            .extract_if(|_, (deadline, reply)| {
                reply.is_closed() || deadline.is_some_and(|deadline| now >= deadline)
            })
            .map(|(id, _)| id)
            .collect()
    }

    pub(super) fn receive(&mut self, event: &Event) -> bool {
        match event {
            Event::Item { request_id, value } => {
                let Some((_, reply)) = self.pending.get(request_id) else {
                    return false;
                };
                let _ = reply.try_send(Ok(value.clone()));
                true
            }
            Event::Done { request_id, value } => {
                let Some((deadline, reply)) = self.pending.remove(request_id) else {
                    return false;
                };
                if deadline.is_some() {
                    let _ = reply.try_send(Ok(value.clone()));
                }
                true
            }
            Event::Failed {
                request_id,
                message,
                error,
            } => {
                let Some((_, reply)) = self.pending.remove(request_id) else {
                    return false;
                };
                let field = |key: &str| {
                    let error = error.as_ref()?;
                    error[key].as_str().map(str::to_owned)
                };
                let tag = field("_tag");
                let _ = reply.try_send(Err(Failure {
                    message: if tag.is_some() {
                        message.clone()
                    } else {
                        String::new()
                    },
                    tag,
                    reason: field("reason"),
                    label: field("label"),
                }));
                true
            }
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reply_reaches_its_caller_once_and_a_dropped_caller_stops_the_call() {
        let (mut rpc, mut calls) = (Session::new(), Calls::default());
        let access = Access {
            epoch: 3,
            read: true,
            ..Access::default()
        };
        let ask = |epoch, method| {
            let (reply, answers) = async_channel::unbounded();
            let payload = json!({"threadId":"a"});
            (
                Request {
                    epoch,
                    method,
                    payload,
                    reply,
                },
                answers,
            )
        };
        let (stale, answers) = ask(2, Method::Dispatch);
        assert!(calls.start(&mut rpc, access, stale).is_none());
        assert!(answers.is_closed());

        let (request, answers) = ask(3, Method::Dispatch);
        let frame = calls.start(&mut rpc, access, request).unwrap();
        assert!(frame.contains("commandId"));
        let id = calls.pending.keys().next().unwrap().clone();
        let failed = Event::Failed {
            request_id: id,
            message: "Not here".into(),
            error: Some(json!({"_tag":"SecretRequestError"})),
        };
        assert!(calls.receive(&failed));
        assert!(!calls.receive(&failed));
        let failure = answers.try_recv().unwrap().unwrap_err();
        assert_eq!(failure.known(&["SecretRequestError"]), Some("Not here"));
        assert_eq!(failure.known(&["PeerLinkRequestError"]), None);

        let (request, answers) = ask(3, Method::CommandOutput);
        calls.start(&mut rpc, access, request).unwrap();
        assert!(calls.expire(Instant::now()).is_empty());
        drop(answers);
        assert_eq!(calls.expire(Instant::now()).len(), 1);
    }
}
