use super::*;
use crate::preview_tunnel::PreviewTunnel;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde_json::{Value, json};
use std::{
    io,
    os::fd::{AsRawFd, FromRawFd, OwnedFd},
    path::Path,
    process::Stdio,
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    net::UnixStream,
    process::Command,
};

const START: &str = "Could not start the private preview browser.";
const CLOSED: &str = "The private preview browser disconnected.";
const FAILED: &str = "The environment could not open this page through the tunnel.";
const LIMIT: usize = 12 * 1024 * 1024;
const SIZE: PreviewViewport = PreviewViewport {
    width: 1200,
    height: 800,
};

pub(crate) async fn view(
    base: String,
    auth: ConnectionAuth,
    page: crate::preview::PageUrl,
    feed: Feed,
) {
    let Some(url) = page.validated() else {
        feed.publish(View::Ended(FAILED));
        return;
    };
    let prepare = async {
        let binary = crate::preview_chrome::executable().await?;
        let tunnel = PreviewTunnel::bind(move |port| {
            let base = base.clone();
            let auth = auth.clone();
            async move {
                let ticket = media_ticket(&base, &auth)
                    .await
                    .map_err(|e| e.label().to_owned())?;
                media_socket_url(
                    &base,
                    &auth,
                    "/api/preview/tunnel",
                    &ticket,
                    &[("port", &port.to_string())],
                )
                .map_err(|e| e.label().to_owned())
            }
        })
        .await
        .map_err(|_| FAILED)?;
        Ok::<_, &'static str>((binary, tunnel))
    };
    let prepared = tokio::select! {
        biased;
        _ = feed.closed() => return,
        result = prepare => result
    };
    let result = match prepared {
        Ok((binary, tunnel)) => {
            feed.publish(View::Waiting);
            let result = render(&binary, &url, tunnel.port(), &feed).await;
            tunnel.close().await;
            result
        }
        Err(error) => Err(error),
    };
    feed.clear_control();
    if let Err(message) = result {
        feed.publish(View::Ended(message));
    }
}

// Chromium reads commands on fd 3 and writes replies on fd 4. A private socket
// pair keeps the debugging interface off the network, including loopback.
fn pipe(command: &mut Command) -> io::Result<UnixStream> {
    let (client, browser) = std::os::unix::net::UnixStream::pair()?;
    client.set_nonblocking(true)?;
    // SAFETY: fcntl creates a new owned descriptor outside the two target slots.
    let fd = unsafe { libc::fcntl(browser.as_raw_fd(), libc::F_DUPFD_CLOEXEC, 5) };
    if fd < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the new descriptor stays alive in the closure through spawn.
    // Only async-signal-safe dup2 and errno access run in the child.
    unsafe {
        let socket = OwnedFd::from_raw_fd(fd);
        command.pre_exec(move || {
            if libc::dup2(socket.as_raw_fd(), 3) < 0 || libc::dup2(socket.as_raw_fd(), 4) < 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(())
        });
    }
    UnixStream::from_std(client)
}

struct DevTools {
    socket: BufReader<UnixStream>,
    buffer: Vec<u8>,
    id: u64,
    session: Option<String>,
}

impl DevTools {
    async fn send(&mut self, method: &str, params: Value) -> Result<(), &'static str> {
        self.id += 1;
        let mut message = json!({"id":self.id,"method":method,"params":params});
        if let Some(session) = &self.session {
            message["sessionId"] = json!(session);
        }
        let mut bytes = serde_json::to_vec(&message).map_err(|_| CLOSED)?;
        bytes.push(0);
        tokio::time::timeout(WRITE_TIMEOUT, self.socket.get_mut().write_all(&bytes))
            .await
            .map_err(|_| CLOSED)?
            .map_err(|_| CLOSED)
    }

    async fn next(&mut self) -> Result<Value, &'static str> {
        // Input may win select mid-message. Keep the prefix and its remaining budget.
        let remaining = LIMIT - self.buffer.len();
        (&mut self.socket)
            .take(remaining as u64)
            .read_until(0, &mut self.buffer)
            .await
            .map_err(|_| CLOSED)?;
        if self.buffer.pop() != Some(0) {
            return Err(CLOSED);
        }
        let event = serde_json::from_slice(&self.buffer).map_err(|_| CLOSED)?;
        self.buffer.clear();
        Ok(event)
    }

    async fn call(&mut self, method: &str, params: Value) -> Result<Value, &'static str> {
        self.send(method, params).await?;
        loop {
            let mut message = self.next().await?;
            if message["id"] == self.id {
                if message.get("error").is_some() {
                    return Err(START);
                }
                return Ok(message["result"].take());
            }
        }
    }

    async fn navigate(&mut self, url: &url::Url) -> Result<(), &'static str> {
        self.call("Browser.setDownloadBehavior", json!({"behavior":"deny"}))
            .await?;
        let targets = self.call("Target.getTargets", json!({})).await?;
        let page = targets["targetInfos"]
            .as_array()
            .and_then(|infos| infos.iter().find(|info| info["type"] == "page"))
            .ok_or(START)?;
        let attached = self
            .call(
                "Target.attachToTarget",
                json!({"targetId":page["targetId"],"flatten":true}),
            )
            .await?;
        self.session = Some(attached["sessionId"].as_str().ok_or(START)?.to_owned());
        self.call("Page.enable", json!({})).await?;
        self.call("Page.bringToFront", json!({})).await?;
        self.call(
            "Emulation.setDeviceMetricsOverride",
            json!({"width":SIZE.width,"height":SIZE.height,"deviceScaleFactor":1,"mobile":false}),
        )
        .await?;
        let navigation = self
            .call("Page.navigate", json!({"url":url.as_str()}))
            .await?;
        if navigation.get("errorText").is_some() || navigation["isDownload"] == true {
            return Err(FAILED);
        }
        // Navigation commits can swap renderers. Start capture on the committed page.
        if let Some(loader) = navigation["loaderId"].as_str() {
            let tree = self.call("Page.getFrameTree", json!({})).await?;
            if tree["frameTree"]["frame"]["loaderId"] != loader {
                loop {
                    let event = self.next().await?;
                    if event["method"] == "Page.frameNavigated"
                        && event["params"]["frame"]["loaderId"] == loader
                    {
                        break;
                    }
                }
            }
        }
        self.send(
            "Page.startScreencast",
            json!({"format":"jpeg","quality":85,"maxWidth":SIZE.width,"maxHeight":SIZE.height}),
        )
        .await
    }

    async fn input(&mut self, input: Input, feed: &Feed) -> Result<(), &'static str> {
        let (method, params) = match input {
            Input::TakeControl | Input::ReleaseControl => {
                let generation = feed.input.control().ok_or(CLOSED)?.generation + 1;
                feed.publish_control(PreviewControl {
                    can_operate: true,
                    controller: if input == Input::TakeControl {
                        "you"
                    } else {
                        "none"
                    }
                    .into(),
                    generation,
                });
                return Ok(());
            }
            Input::Mouse {
                action,
                x,
                y,
                button,
                buttons,
                click_count,
                modifiers,
            } => {
                let kind = match action {
                    MouseAction::Down => "mousePressed",
                    MouseAction::Up => "mouseReleased",
                    MouseAction::Move => "mouseMoved",
                };
                (
                    "Input.dispatchMouseEvent",
                    json!({"type":kind,"x":x,"y":y,"button":button.as_str(),"buttons":buttons,"clickCount":click_count,"modifiers":modifiers}),
                )
            }
            Input::Wheel {
                x,
                y,
                delta_x,
                delta_y,
                modifiers,
            } => (
                "Input.dispatchMouseEvent",
                json!({"type":"mouseWheel","x":x,"y":y,"deltaX":delta_x,"deltaY":delta_y,"modifiers":modifiers}),
            ),
            Input::Key {
                action,
                key,
                code,
                key_code,
                text,
                modifiers,
            } => {
                let kind = if action == KeyAction::Up {
                    "keyUp"
                } else if text.is_some() {
                    "keyDown"
                } else {
                    "rawKeyDown"
                };
                (
                    "Input.dispatchKeyEvent",
                    json!({"type":kind,"key":key,"code":code,"windowsVirtualKeyCode":key_code.unwrap_or_default(),"text":text.unwrap_or_default(),"modifiers":modifiers}),
                )
            }
        };
        self.send(method, params).await
    }

    async fn handle_event(&mut self, msg: Value, feed: &Feed) -> Result<bool, &'static str> {
        if msg.get("error").is_some() || msg["method"] == "Target.detachedFromTarget" {
            return Err(CLOSED);
        }
        if msg["method"] != "Page.screencastFrame"
            || msg["sessionId"].as_str() != self.session.as_deref()
        {
            return Ok(false);
        }
        let id = msg["params"]["sessionId"].as_u64().ok_or(CLOSED)?;
        let frame = tokio::task::spawn_blocking(move || {
            let bytes = STANDARD.decode(msg["params"]["data"].as_str()?).ok()?;
            decode(&bytes)
        })
        .await
        .ok()
        .flatten()
        .ok_or(CLOSED)?;
        feed.publish(View::Frame(frame));
        self.send("Page.screencastFrameAck", json!({"sessionId":id}))
            .await?;
        Ok(true)
    }

    async fn stream(&mut self, feed: &Feed) -> Result<(), &'static str> {
        let mut input = feed.take_input_receiver().ok_or(CLOSED)?;
        feed.publish_viewport(SIZE);
        feed.publish_control(PreviewControl {
            can_operate: true,
            controller: "you".into(),
            generation: 1,
        });
        let first = tokio::time::sleep(Duration::from_secs(20));
        tokio::pin!(first);
        let mut waiting = true;
        loop {
            tokio::select! {
                _ = &mut first, if waiting => return Err(FAILED),
                _ = feed.input.reconnect.notified() => return Err(CLOSED),
                Some(queued) = input.recv() => {
                    if feed.input_allowed(&queued) {
                        self.input(queued.input, feed).await?;
                    }
                }
                msg = self.next() => {
                    if self.handle_event(msg?, feed).await? {
                        waiting = false;
                    }
                }
            }
        }
    }
}

async fn render(binary: &Path, url: &url::Url, port: u16, feed: &Feed) -> Result<(), &'static str> {
    let home = tempfile::tempdir().map_err(|_| START)?;
    let mut command = Command::new(binary);
    let mut profile = std::ffi::OsString::from("--user-data-dir=");
    profile.push(home.path().join("profile"));
    command
        .env_clear()
        .env("HOME", home.path())
        .current_dir(home.path())
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true)
        .arg(profile)
        .arg(format!("--proxy-server=socks5://127.0.0.1:{port}"))
        .args([
            "--remote-debugging-pipe",
            "--proxy-bypass-list=<-loopback>",
            "--disable-quic",
            "--disable-background-networking",
            "--disable-component-update",
            "--disable-sync",
            "--no-first-run",
            "--disable-default-apps",
            "--disable-extensions",
            "--disable-dev-shm-usage",
            "--force-webrtc-ip-handling-policy=disable_non_proxied_udp",
            "about:blank",
        ]);
    let socket = pipe(&mut command).map_err(|_| START)?;
    let mut child = command.spawn().map_err(|_| START)?;
    drop(command);
    let mut browser = DevTools {
        socket: BufReader::new(socket),
        buffer: Vec::new(),
        id: 0,
        session: None,
    };
    let result = tokio::select! {
        _ = feed.closed() => Ok(()),
        result = async {
            tokio::time::timeout(Duration::from_secs(30), browser.navigate(url))
                .await.map_err(|_| FAILED)??;
            browser.stream(feed).await
        } => result
    };
    drop(browser);
    let _ = child.kill().await;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    #[tokio::test]
    async fn chromium_routes_loopback_through_its_owner_and_forwards_input() {
        let Some(binary) = std::env::var_os("T3CODE_GPUI_TEST_HEADLESS_SHELL") else {
            return;
        };
        let local = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = local.local_addr().unwrap().port();
        let remote = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = remote.local_addr().unwrap();
        let tunnel = PreviewTunnel::bind(move |requested| async move {
            assert_eq!(port, requested);
            Ok(url::Url::parse(&format!("ws://{addr}/api/preview/tunnel?port={port}")).unwrap())
        })
        .await
        .unwrap();
        let url = url::Url::parse(&format!("http://localhost:{port}/fixture")).unwrap();
        let serve = async {
            loop {
                let (stream, _) = remote.accept().await.unwrap();
                tokio::spawn(async move {
                    let mut ws = tokio_tungstenite::accept_async(stream).await.unwrap();
                    let mut request = Vec::new();
                    while let Some(Ok(Message::Binary(data))) = ws.next().await {
                        request.extend_from_slice(&data);
                        if request.windows(4).any(|w| w == b"\r\n\r\n") {
                            break;
                        }
                    }
                    if request.is_empty() {
                        return;
                    }
                    let body = r#"<!doctype html><body style="margin:0;height:200vh;background:red"
                        onclick="this.style.background='blue'"
                        onkeydown="if(event.key==='a') this.style.background='lime'">
                        <div style="position:absolute;top:48px;width:100%;height:100%;background:black"></div>"#;
                    let response = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                        body.len()
                    );
                    ws.send(Message::binary(response.into_bytes()))
                        .await
                        .unwrap();
                    let _ = ws.close(None).await;
                });
            }
        };
        let (feed, mut rx) = Feed::channel();
        feed.set_active(true);
        feed.set_permission(true);
        feed.bind_tab("synthetic");
        async fn wait_color(rx: &mut watch::Receiver<View>, expected: [u8; 3]) {
            tokio::time::timeout(
                Duration::from_secs(8),
                rx.wait_for(|view| {
                    let View::Frame(frame) = view else {
                        return false;
                    };
                    frame
                        .as_bytes(0)
                        .unwrap()
                        .iter()
                        .zip(expected)
                        .all(|(a, b)| a.abs_diff(b) < 20)
                }),
            )
            .await
            .expect("expected browser frame")
            .unwrap();
        }
        let exercise = async {
            wait_color(&mut rx, [0, 0, 255]).await;
            for action in [MouseAction::Down, MouseAction::Up] {
                feed.enqueue_input(Input::Mouse {
                    action,
                    x: 32.,
                    y: 32.,
                    button: MouseButton::Left,
                    buttons: if action == MouseAction::Down { 1 } else { 0 },
                    click_count: 1,
                    modifiers: 0,
                })
                .unwrap();
            }
            wait_color(&mut rx, [255, 0, 0]).await;
            for action in [KeyAction::Down, KeyAction::Up] {
                feed.enqueue_input(Input::Key {
                    action,
                    key: "a".into(),
                    code: "KeyA".into(),
                    key_code: Some(65),
                    text: (action == KeyAction::Down).then(|| "a".into()),
                    modifiers: 0,
                })
                .unwrap();
            }
            wait_color(&mut rx, [0, 255, 0]).await;
            feed.enqueue_input(Input::Wheel {
                x: 32.,
                y: 32.,
                delta_x: 0.,
                delta_y: 80.,
                modifiers: 0,
            })
            .unwrap();
            wait_color(&mut rx, [0, 0, 0]).await;
        };
        let proxy = tunnel.port();
        let run = render(Path::new(&binary), &url, proxy, &feed);
        tokio::pin!(run);
        tokio::select! {
            biased;
            _ = local.accept() => panic!("remote page reached the local port"),
            result = &mut run => panic!("preview ended: {result:?}"),
            _ = serve => unreachable!(),
            result = tokio::time::timeout(Duration::from_secs(18),exercise) => result.unwrap()
        }
        drop(rx);
        tokio::time::timeout(Duration::from_secs(5), run)
            .await
            .unwrap()
            .unwrap();
        tunnel.close().await;
        let (feed, _receiver) = Feed::channel();
        tokio::select! {
            biased;
            _ = local.accept() => panic!("closed proxy fell back to local port"),
            result = tokio::time::timeout(Duration::from_secs(12), render(Path::new(&binary), &url, proxy, &feed)) => {
                assert_eq!(result.unwrap(), Err(FAILED))
            }
        }
    }
}
