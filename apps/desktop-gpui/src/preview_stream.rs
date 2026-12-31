use crate::auth::{ConnectionAuth, TicketResult};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use gpui::RenderImage;
use std::{
    io::Cursor,
    sync::{
        Arc, LazyLock, Mutex,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::sync::{Notify, mpsc, watch};
use tokio_tungstenite::tungstenite::{Error, Message, protocol::WebSocketConfig};

#[cfg(unix)]
pub(crate) mod chromium;
#[cfg(target_os = "macos")]
mod h264;
#[cfg(target_os = "macos")]
mod webrtc;

const TICKET_PATH: &str = "/api/auth/websocket-ticket/media";
const STREAM_PATH: &str = "/api/preview-stream/ws";
const SOCKET_LIMIT: usize = 8 * 1024 * 1024;
const ACK: &str = r#"{"type":"ack"}"#;
const INPUT_CAPACITY: usize = 128;
const WRITE_TIMEOUT: Duration = Duration::from_secs(3);

static HTTP: LazyLock<reqwest::Client> = LazyLock::new(|| {
    reqwest::Client::builder()
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .expect("static preview HTTP client configuration")
});

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum End {
    Unauthorized,
    Closed,
    Unavailable,
    Disconnected,
}

impl End {
    fn label(self) -> &'static str {
        match self {
            Self::Unauthorized => "Browser preview access was denied.",
            Self::Closed => "Browser preview closed.",
            Self::Unavailable => "Live browser preview is unavailable.",
            Self::Disconnected => "Browser preview disconnected. Reconnecting…",
        }
    }
}

#[derive(Clone, Debug)]
pub enum View {
    Connecting,
    Waiting,
    Frame(Arc<RenderImage>),
    Ended(&'static str),
}

#[derive(Clone, Debug)]
pub struct PreviewControl {
    pub can_operate: bool,
    pub controller: String,
    pub generation: u64,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PreviewViewport {
    pub width: u32,
    pub height: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    None,
    Left,
    Middle,
    Right,
}

impl MouseButton {
    fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Left => "left",
            Self::Middle => "middle",
            Self::Right => "right",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Move,
    Down,
    Up,
}

impl MouseAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Move => "move",
            Self::Down => "down",
            Self::Up => "up",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum KeyAction {
    Down,
    Up,
}

impl KeyAction {
    fn as_str(self) -> &'static str {
        match self {
            Self::Down => "down",
            Self::Up => "up",
        }
    }
}

/// The browser preview's existing WebSocket control protocol. Coordinates are page CSS pixels.
#[derive(Clone, Debug, PartialEq)]
pub enum Input {
    TakeControl,
    ReleaseControl,
    Mouse {
        action: MouseAction,
        x: f64,
        y: f64,
        button: MouseButton,
        buttons: u8,
        click_count: u32,
        modifiers: u8,
    },
    Wheel {
        x: f64,
        y: f64,
        delta_x: f64,
        delta_y: f64,
        modifiers: u8,
    },
    Key {
        action: KeyAction,
        key: String,
        code: String,
        key_code: Option<u32>,
        text: Option<String>,
        modifiers: u8,
    },
}

impl Input {
    fn needs_local_control(&self) -> bool {
        !matches!(self, Self::TakeControl)
    }

    fn to_json(&self) -> serde_json::Value {
        match self {
            Self::TakeControl => serde_json::json!({ "type": "takeControl" }),
            Self::ReleaseControl => serde_json::json!({ "type": "releaseControl" }),
            Self::Mouse {
                action,
                x,
                y,
                button,
                buttons,
                click_count,
                modifiers,
            } => serde_json::json!({
                "type": "mouse",
                "action": action.as_str(),
                "x": x,
                "y": y,
                "button": button.as_str(),
                "buttons": buttons,
                "clickCount": click_count,
                "modifiers": modifiers,
            }),
            Self::Wheel {
                x,
                y,
                delta_x,
                delta_y,
                modifiers,
            } => serde_json::json!({
                "type": "wheel",
                "x": x,
                "y": y,
                "deltaX": delta_x,
                "deltaY": delta_y,
                "modifiers": modifiers,
            }),
            Self::Key {
                action,
                key,
                code,
                key_code,
                text,
                modifiers,
            } => {
                let mut message = serde_json::json!({
                    "type": "key",
                    "action": action.as_str(),
                    "key": key,
                    "code": code,
                    "modifiers": modifiers,
                });
                if let Some(key_code) = key_code {
                    message["keyCode"] = serde_json::json!(key_code);
                }
                if let Some(text) = text {
                    message["text"] = serde_json::json!(text);
                }
                message
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct QueuedInput {
    pub input: Input,
    pub tab: String,
    pub session: u64,
    pub generation: u64,
    pub epoch: u64,
}

/// A cloneable handle to the input side of a preview stream. It deliberately does not own the
/// frame sender, so dropping the viewer still closes the frame channel even while a mounted
/// surface holds the handle.
#[derive(Clone, Debug)]
pub struct InputHandle {
    control: Arc<Mutex<Option<PreviewControl>>>,
    viewport: Arc<Mutex<Option<PreviewViewport>>>,
    input: mpsc::Sender<QueuedInput>,
    reconnect: Arc<Notify>,
    permission: Arc<AtomicBool>,
    active: Arc<AtomicBool>,
    tab: Arc<Mutex<Option<String>>>,
    session: Arc<AtomicU64>,
    epoch: Arc<AtomicU64>,
}

impl InputHandle {
    pub fn control(&self) -> Option<PreviewControl> {
        self.control.lock().ok().and_then(|current| current.clone())
    }

    pub fn viewport(&self) -> Option<PreviewViewport> {
        self.viewport.lock().ok().and_then(|current| *current)
    }

    pub(crate) fn bind_tab(&self, tab: &str) {
        if let Ok(mut current) = self.tab.lock() {
            *current = Some(tab.to_owned());
        }
    }

    fn advance_session(&self) {
        self.session.fetch_add(1, Ordering::AcqRel);
        self.invalidate_input();
    }

    fn invalidate_input(&self) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
    }

    pub fn epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub fn set_permission(&self, allowed: bool) {
        self.permission.store(allowed, Ordering::Release);
        if !allowed {
            self.invalidate_input();
        }
    }

    pub fn set_active(&self, active: bool) {
        self.active.store(active, Ordering::Release);
        if !active {
            self.invalidate_input();
        }
    }

    /// The owning tab/session went away; queued input must never reach a replacement.
    pub fn deactivate(&self) {
        self.active.store(false, Ordering::Release);
        self.permission.store(false, Ordering::Release);
        self.invalidate_input();
    }

    pub fn publish_control(&self, control: PreviewControl) {
        let Ok(mut current) = self.control.lock() else {
            return;
        };
        let generation_changed = current
            .as_ref()
            .is_some_and(|previous| previous.generation != control.generation);
        let lost = !control.can_operate || control.controller != "you";
        *current = Some(control);
        drop(current);
        if generation_changed || lost {
            self.invalidate_input();
        }
    }

    pub fn clear_control(&self) {
        if let Ok(mut current) = self.control.lock() {
            *current = None;
        }
        self.invalidate_input();
    }

    /// Enqueues only when the owning environment's current grant, this exact tab/session/control
    /// generation, and local control all allow it. The send side checks the same conditions again
    /// so a queued input can never cross a permission, control, tab, or session change.
    pub fn enqueue_input(&self, input: Input) -> Option<QueuedInput> {
        if !self.permission.load(Ordering::Acquire) || !self.active.load(Ordering::Acquire) {
            return None;
        }
        let tab = self.tab.lock().ok()?.clone()?;
        let control = self.control()?;
        if !control.can_operate {
            return None;
        }
        if input.needs_local_control() && control.controller != "you" {
            return None;
        }
        let queued = QueuedInput {
            input,
            tab,
            session: self.session.load(Ordering::Acquire),
            generation: control.generation,
            epoch: self.epoch(),
        };
        match self.input.try_send(queued.clone()) {
            Ok(()) => Some(queued),
            Err(mpsc::error::TrySendError::Full(_)) => {
                // Pointer moves can be replaced by the next position. A lost button or key
                // transition must end the socket so the server can release its input state.
                if !matches!(
                    queued.input,
                    Input::Mouse {
                        action: MouseAction::Move,
                        ..
                    }
                ) {
                    self.clear_control();
                    self.reconnect.notify_one();
                }
                None
            }
            Err(mpsc::error::TrySendError::Closed(_)) => None,
        }
    }

    fn input_allowed(&self, queued: &QueuedInput) -> bool {
        if !self.permission.load(Ordering::Acquire) || !self.active.load(Ordering::Acquire) {
            return false;
        }
        if self.tab.lock().ok().and_then(|tab| tab.clone()).as_deref() != Some(&queued.tab) {
            return false;
        }
        if self.session.load(Ordering::Acquire) != queued.session
            || self.epoch.load(Ordering::Acquire) != queued.epoch
        {
            return false;
        }
        let Some(control) = self.control() else {
            return false;
        };
        if !control.can_operate || control.generation != queued.generation {
            return false;
        }
        !queued.input.needs_local_control() || control.controller == "you"
    }
}

#[derive(Clone, Debug)]
pub struct Feed {
    frames: watch::Sender<View>,
    input: InputHandle,
    input_rx: Arc<Mutex<Option<mpsc::Receiver<QueuedInput>>>>,
}

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        self.frames.same_channel(&other.frames)
    }
}
impl Eq for Feed {}

impl Feed {
    pub fn channel() -> (Self, watch::Receiver<View>) {
        let (tx, rx) = watch::channel(View::Connecting);
        let (input_tx, input_rx) = mpsc::channel(INPUT_CAPACITY);
        (
            Self {
                frames: tx,
                input: InputHandle {
                    control: Arc::new(Mutex::new(None)),
                    viewport: Arc::new(Mutex::new(None)),
                    input: input_tx,
                    reconnect: Arc::new(Notify::new()),
                    permission: Arc::new(AtomicBool::new(false)),
                    active: Arc::new(AtomicBool::new(false)),
                    tab: Arc::new(Mutex::new(None)),
                    session: Arc::new(AtomicU64::new(0)),
                    epoch: Arc::new(AtomicU64::new(0)),
                },
                input_rx: Arc::new(Mutex::new(Some(input_rx))),
            },
            rx,
        )
    }

    pub fn publish(&self, view: View) {
        self.frames.send_replace(view);
    }

    #[cfg(test)]
    pub fn control(&self) -> Option<PreviewControl> {
        self.input.control()
    }

    pub fn publish_viewport(&self, viewport: PreviewViewport) {
        if let Ok(mut current) = self.input.viewport.lock() {
            *current = Some(viewport);
        }
    }

    pub(crate) fn bind_tab(&self, tab: &str) {
        self.input.bind_tab(tab);
    }

    fn advance_session(&self) {
        self.input.advance_session();
    }

    pub fn set_permission(&self, allowed: bool) {
        self.input.set_permission(allowed);
    }

    pub fn set_active(&self, active: bool) {
        self.input.set_active(active);
    }

    #[cfg(test)]
    pub fn deactivate(&self) {
        self.input.deactivate();
    }

    pub fn publish_control(&self, control: PreviewControl) {
        self.input.publish_control(control);
        self.touch();
    }

    pub fn clear_control(&self) {
        self.input.clear_control();
        self.touch();
    }

    fn touch(&self) {
        let view = self.frames.borrow().clone();
        self.frames.send_replace(view);
    }

    pub fn take_input_receiver(&self) -> Option<mpsc::Receiver<QueuedInput>> {
        self.input_rx.lock().ok()?.take()
    }

    #[cfg(test)]
    pub fn enqueue_input(&self, input: Input) -> Option<QueuedInput> {
        self.input.enqueue_input(input)
    }

    fn input_allowed(&self, queued: &QueuedInput) -> bool {
        self.input.input_allowed(queued)
    }

    pub fn input_handle(&self) -> InputHandle {
        self.input.clone()
    }

    pub async fn closed(&self) {
        self.frames.closed().await;
    }
}

pub async fn view(
    base: String,
    auth: ConnectionAuth,
    thread: String,
    tab: String,
    interactive: bool,
    feed: Feed,
) {
    feed.bind_tab(&tab);
    feed.set_active(true);
    let mut input = feed
        .take_input_receiver()
        .expect("the preview input receiver is taken once");
    let run = async {
        let mut delay = Duration::from_millis(500);
        loop {
            let mut received_frame = false;
            feed.advance_session();
            feed.clear_control();
            let ended = match tokio::time::timeout(
                Duration::from_secs(8),
                connect(&base, &auth, &thread, &tab, interactive),
            )
            .await
            {
                Ok(Ok(mut socket)) => {
                    feed.publish(View::Waiting);
                    receive_frames(&mut socket, &feed, &mut input, &mut received_frame).await
                }
                Ok(Err(end)) => end,
                Err(_) => End::Disconnected,
            };
            feed.clear_control();
            feed.publish(View::Ended(ended.label()));
            if ended != End::Disconnected {
                break;
            }
            if received_frame {
                delay = Duration::from_millis(500);
            }
            tokio::time::sleep(delay).await;
            delay = (delay * 2).min(Duration::from_secs(10));
        }
    };
    tokio::select! {
        biased;
        _ = feed.frames.closed() => {}
        _ = run => {}
    }
}

async fn connect(
    base: &str,
    auth: &ConnectionAuth,
    thread: &str,
    tab: &str,
    interactive: bool,
) -> Result<impl Stream<Item = Result<Message, Error>> + Sink<Message, Error = Error> + Unpin, End>
{
    let ticket = media_ticket(base, auth).await?;
    let url = stream_url(base, auth, thread, tab, interactive, &ticket)?;
    open_socket(url.to_string()).await
}

async fn open_socket(
    request: impl tokio_tungstenite::tungstenite::client::IntoClientRequest + Unpin,
) -> Result<impl Stream<Item = Result<Message, Error>> + Sink<Message, Error = Error> + Unpin, End>
{
    let config = WebSocketConfig::default()
        .max_frame_size(Some(SOCKET_LIMIT))
        .max_message_size(Some(SOCKET_LIMIT));
    let (socket, _) = tokio_tungstenite::connect_async_with_config(request, Some(config), false)
        .await
        .map_err(|error| match error {
            Error::Http(response) => match response.status().as_u16() {
                401 | 403 => End::Unauthorized,
                500..=599 => End::Disconnected,
                _ => End::Unavailable,
            },
            _ => End::Disconnected,
        })?;
    Ok(socket)
}

async fn media_ticket(base: &str, auth: &ConnectionAuth) -> Result<String, End> {
    let mut response = auth
        .post_json(&HTTP, base, TICKET_PATH, None)
        .await
        .map_err(|_| End::Disconnected)?;
    if response.status() == reqwest::StatusCode::NOT_FOUND {
        response = auth
            .post_json(&HTTP, base, "/api/auth/websocket-ticket", None)
            .await
            .map_err(|_| End::Disconnected)?;
    }
    let status = response.status();
    if matches!(status.as_u16(), 401 | 403) {
        return Err(End::Unauthorized);
    }
    if !status.is_success() {
        return Err(if status.is_server_error() {
            End::Disconnected
        } else {
            End::Unavailable
        });
    }
    let TicketResult { ticket } = response.json().await.map_err(|_| End::Unavailable)?;
    Ok(ticket)
}

fn media_url(
    base: &str,
    path: &[&str],
    query: &[(&str, &str)],
    ticket: &str,
) -> Result<reqwest::Url, End> {
    let mut url = reqwest::Url::parse(base).map_err(|_| End::Unavailable)?;
    if !matches!(url.scheme(), "http" | "https") {
        return Err(End::Unavailable);
    }
    url.set_path("");
    url.set_query(None);
    url.set_fragment(None);
    {
        let mut segments = url.path_segments_mut().map_err(|_| End::Unavailable)?;
        for segment in path {
            segments.push(segment);
        }
    }
    url.query_pairs_mut().extend_pairs(query.iter().copied());
    url.query_pairs_mut().append_pair("wsTicket", ticket);
    Ok(url)
}

#[derive(Clone, Copy)]
struct Hub<'a> {
    base: &'a str,
    auth: &'a ConnectionAuth,
    host: &'a str,
    device: &'a str,
    vendor: &'static str,
}

impl Hub<'_> {
    async fn request(
        &self,
        method: reqwest::Method,
        suffix: &[&str],
        query: &[(&str, &str)],
    ) -> Result<reqwest::RequestBuilder, End> {
        let ticket = media_ticket(self.base, self.auth).await?;
        self.signed_request(method, suffix, query, &ticket)
    }

    fn signed_request(
        &self,
        method: reqwest::Method,
        suffix: &[&str],
        query: &[(&str, &str)],
        ticket: &str,
    ) -> Result<reqwest::RequestBuilder, End> {
        let path = [&["api", "device-hub", "vendor", self.vendor][..], suffix].concat();
        let query = [query, &[("hostId", self.host)]].concat();
        let url = media_url(self.base, &path, &query, ticket)?;
        let mut request = HTTP.request(method.clone(), url.clone());
        if let ConnectionAuth::Dpop(session) = self.auth {
            let proof =
                crate::auth_dpop::proof(&session.key, method.as_str(), url.as_str(), Some(ticket))
                    .map_err(|_| End::Unavailable)?;
            request = request.header("dpop", proof);
        }
        Ok(request)
    }
}

pub async fn device(
    base: String,
    auth: ConnectionAuth,
    host_id: String,
    device_id: String,
    platform: String,
    feed: Feed,
) {
    let stream = async {
        let ios = platform == "ios";
        let hub = Hub {
            base: &base,
            auth: &auth,
            host: &host_id,
            device: &device_id,
            vendor: if ios { "serve-sim" } else { "serve-emu" },
        };
        #[cfg(target_os = "macos")]
        {
            let result = if ios {
                h264::avcc(hub, &feed).await
            } else {
                match webrtc::play(hub, &feed, false).await {
                    Err(End::Unavailable | End::Disconnected)
                        if feed.input.permission.load(Ordering::Acquire) =>
                    {
                        h264::semu(hub, &feed).await
                    }
                    result => result,
                }
            };
            if let Err(end @ (End::Unauthorized | End::Closed)) = result {
                feed.publish(View::Ended(device_end_label(end)));
                return;
            }
        }
        if ios {
            device_mjpeg(hub, &feed).await;
        } else {
            device_screenshots(hub, &feed).await;
        }
    };
    tokio::select! {
        _ = feed.closed() => {}
        _ = stream => {}
    }
}

async fn device_mjpeg(hub: Hub<'_>, feed: &Feed) {
    let path = ["helper", hub.device, "stream.mjpeg"];
    let mut delay = Duration::from_millis(500);
    loop {
        let mut received_frame = false;
        let ended = match hub.request(reqwest::Method::GET, &path, &[]).await {
            Ok(request) => match request.send().await {
                Ok(response) => {
                    let status = response.status();
                    if matches!(status.as_u16(), 401 | 403) {
                        End::Unauthorized
                    } else if status == reqwest::StatusCode::CONFLICT {
                        // WebRTC-only hosts refuse MJPEG but still expose the hub screenshot route.
                        drop(response);
                        return device_screenshots(hub, feed).await;
                    } else if status.is_success() {
                        feed.publish(View::Waiting);
                        receive_mjpeg(response, feed, &mut received_frame).await
                    } else if status.is_server_error() {
                        End::Disconnected
                    } else {
                        End::Unavailable
                    }
                }
                Err(_) => End::Disconnected,
            },
            Err(end) => end,
        };
        feed.publish(View::Ended(device_end_label(ended)));
        if ended != End::Disconnected {
            break;
        }
        if received_frame {
            delay = Duration::from_millis(500);
        }
        tokio::select! {
            _ = feed.closed() => break,
            _ = tokio::time::sleep(delay) => {}
        }
        delay = (delay * 2).min(Duration::from_secs(10));
    }
}

async fn receive_mjpeg(
    mut response: reqwest::Response,
    feed: &Feed,
    received_frame: &mut bool,
) -> End {
    let mut buffer = Vec::new();
    loop {
        match response.chunk().await {
            Ok(Some(chunk)) => {
                buffer.extend_from_slice(&chunk);
                if buffer.len() > 32 * 1024 * 1024 {
                    return End::Unavailable;
                }
                while let Some(frame) = take_jpeg(&mut buffer) {
                    if let Ok(Some(frame)) =
                        tokio::task::spawn_blocking(move || decode(&frame)).await
                    {
                        *received_frame = true;
                        feed.publish(View::Frame(frame));
                    }
                }
            }
            Ok(None) => return End::Disconnected,
            Err(_) => return End::Disconnected,
        }
    }
}

fn take_jpeg(buffer: &mut Vec<u8>) -> Option<Vec<u8>> {
    let start = buffer.windows(2).position(|pair| pair == [0xff, 0xd8])?;
    if start > 0 {
        buffer.drain(..start);
    }
    let end = buffer
        .windows(2)
        .position(|pair| pair == [0xff, 0xd9])
        .map(|index| index + 2)?;
    Some(buffer.drain(..end).collect())
}

async fn device_screenshots(hub: Hub<'_>, feed: &Feed) {
    let mut first = true;
    loop {
        let result = async {
            let mut response = hub
                .request(
                    reqwest::Method::POST,
                    &["api", "screenshot"],
                    &[("device", hub.device)],
                )
                .await?
                .timeout(Duration::from_secs(20))
                .send()
                .await
                .map_err(|_| End::Disconnected)?;
            let status = response.status();
            if matches!(status.as_u16(), 401 | 403) {
                return Err(End::Unauthorized);
            }
            if !status.is_success() {
                return Err(if status.is_server_error() {
                    End::Disconnected
                } else {
                    End::Unavailable
                });
            }
            let mut bytes = Vec::new();
            while let Some(chunk) = response.chunk().await.map_err(|_| End::Disconnected)? {
                if bytes.len() + chunk.len() > 32 * 1024 * 1024 {
                    return Err(End::Unavailable);
                }
                bytes.extend_from_slice(&chunk);
            }
            tokio::task::spawn_blocking(move || {
                let format = match image::guess_format(&bytes).ok()? {
                    format @ (image::ImageFormat::Png | image::ImageFormat::Jpeg) => format,
                    _ => return None,
                };
                decode_image(&bytes, format)
            })
            .await
            .ok()
            .flatten()
            .map(View::Frame)
            .ok_or(End::Disconnected)
        }
        .await;
        match result {
            Ok(frame) => {
                if first {
                    feed.publish(View::Waiting);
                    first = false;
                }
                feed.publish(frame);
            }
            Err(end) => {
                feed.publish(View::Ended(device_end_label(end)));
                if end != End::Disconnected {
                    break;
                }
            }
        }
        tokio::select! {
            _ = feed.closed() => break,
            _ = tokio::time::sleep(Duration::from_secs(1)) => {}
        }
    }
}

fn device_end_label(end: End) -> &'static str {
    match end {
        End::Unauthorized => "Device video access was denied.",
        End::Closed => "Device video closed.",
        End::Unavailable => "Live device video is unavailable.",
        End::Disconnected => "Device video disconnected. Reconnecting…",
    }
}

fn stream_url(
    base: &str,
    auth: &ConnectionAuth,
    thread: &str,
    tab: &str,
    interactive: bool,
    ticket: &str,
) -> Result<reqwest::Url, End> {
    media_socket_url(
        base,
        auth,
        STREAM_PATH,
        ticket,
        &[
            ("threadId", thread),
            ("tabId", tab),
            ("interactive", if interactive { "true" } else { "false" }),
            ("maxWidth", "1600"),
            ("maxHeight", "1000"),
        ],
    )
}

fn media_socket_url(
    base: &str,
    auth: &ConnectionAuth,
    path: &str,
    ticket: &str,
    query: &[(&str, &str)],
) -> Result<reqwest::Url, End> {
    // Media uses the environment's HTTP origin, even when its RPC socket has a separate route.
    let mut url = reqwest::Url::parse(base).map_err(|_| End::Unavailable)?;
    let scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err(End::Unavailable),
    };
    url.set_scheme(scheme).map_err(|_| End::Unavailable)?;
    url.set_path(path);
    url.set_query(None);
    url.set_fragment(None);
    url.query_pairs_mut()
        .extend_pairs(query.iter().copied())
        .append_pair("wsTicket", ticket);
    if let ConnectionAuth::Dpop(session) = auth {
        let proof = crate::auth_dpop::upgrade_proof(&session.key, &url, ticket)
            .map_err(|_| End::Unavailable)?;
        url.query_pairs_mut().append_pair("dpop", &proof);
    }
    Ok(url)
}

async fn receive_frames(
    socket: &mut (impl Stream<Item = Result<Message, Error>> + Sink<Message, Error = Error> + Unpin),
    feed: &Feed,
    input: &mut mpsc::Receiver<QueuedInput>,
    received_frame: &mut bool,
) -> End {
    loop {
        tokio::select! {
            biased;
            _ = feed.input.reconnect.notified() => return End::Disconnected,
            message = socket.next() => {
                let message = match message {
                    Some(Ok(message)) => message,
                    _ => return End::Disconnected,
                };
                match message {
                    Message::Binary(jpeg) => {
                        // The empty latency probe uses the same acknowledgment as a JPEG.
                        if !matches!(
                            tokio::time::timeout(WRITE_TIMEOUT, socket.send(Message::text(ACK))).await,
                            Ok(Ok(()))
                        ) {
                            return End::Disconnected;
                        }
                        if !jpeg.is_empty()
                            && let Ok(Some(frame)) =
                                tokio::task::spawn_blocking(move || decode(&jpeg)).await
                        {
                            *received_frame = true;
                            feed.publish(View::Frame(frame));
                        }
                    }
                    Message::Text(text) => {
                        let Ok(value) = serde_json::from_str::<serde_json::Value>(text.as_str()) else {
                            continue;
                        };
                        match value.get("type").and_then(|kind| kind.as_str()) {
                            Some("control") => {
                                let control = PreviewControl {
                                    can_operate: value
                                        .get("canOperate")
                                        .and_then(|value| value.as_bool())
                                        .unwrap_or(false),
                                    controller: value
                                        .get("controller")
                                        .and_then(|value| value.as_str())
                                        .unwrap_or("unclaimed")
                                        .to_owned(),
                                    generation: value
                                        .get("generation")
                                        .and_then(|value| value.as_u64())
                                        .unwrap_or(0),
                                };
                                feed.publish_control(control);
                            }
                            Some("viewport") => {
                                let dimension = |name: &str| {
                                    value
                                        .get(name)
                                        .and_then(|value| value.as_u64())
                                        .and_then(|value| u32::try_from(value).ok())
                                        .filter(|value| *value > 0)
                                };
                                if let (Some(width), Some(height)) =
                                    (dimension("width"), dimension("height"))
                                {
                                    feed.publish_viewport(PreviewViewport { width, height });
                                }
                            }
                            _ => {}
                        }
                    }
                    Message::Ping(_) => {
                        if !matches!(
                            tokio::time::timeout(WRITE_TIMEOUT, socket.flush()).await,
                            Ok(Ok(()))
                        ) {
                            return End::Disconnected;
                        }
                    }
                    Message::Close(frame) => {
                        let _ = tokio::time::timeout(WRITE_TIMEOUT, socket.flush()).await;
                        return match frame.map(|frame| u16::from(frame.code)) {
                            Some(4404) => End::Closed,
                            Some(1008 | 4401 | 4403) => End::Unauthorized,
                            Some(4500 | 4503) => End::Unavailable,
                            _ => End::Disconnected,
                        };
                    }
                    _ => {}
                }
            }
            queued = input.recv() => {
                let Some(queued) = queued else {
                    return End::Closed;
                };
                if feed.input_allowed(&queued)
                    && !matches!(
                        tokio::time::timeout(
                            WRITE_TIMEOUT,
                            socket.send(Message::text(queued.input.to_json().to_string())),
                        ).await,
                        Ok(Ok(()))
                    )
                {
                    return End::Disconnected;
                }
            }
        }
    }
}

fn decode(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    decode_image(bytes, image::ImageFormat::Jpeg)
}

fn decode_image(bytes: &[u8], format: image::ImageFormat) -> Option<Arc<RenderImage>> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), format);
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(4096);
    limits.max_image_height = Some(4096);
    limits.max_alloc = Some(96 * 1024 * 1024);
    reader.limits(limits);
    let mut pixels = reader.decode().ok()?.into_rgba8();
    for pixel in pixels.chunks_exact_mut(4) {
        pixel.swap(0, 2);
    }
    Some(Arc::new(RenderImage::new(smallvec::smallvec![
        image::Frame::new(pixels)
    ])))
}

#[cfg(test)]
pub(crate) fn synthetic_jpeg() -> Vec<u8> {
    let mut jpeg = Vec::new();
    image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
        .encode(
            &[220, 40, 12].repeat(16 * 9),
            16,
            9,
            image::ExtendedColorType::Rgb8,
        )
        .unwrap();
    jpeg
}

#[cfg(test)]
pub(crate) fn synthetic_frame() -> View {
    View::Frame(decode(&synthetic_jpeg()).unwrap())
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;
    use base64::engine::general_purpose::URL_SAFE_NO_PAD;
    use tokio_tungstenite::{
        WebSocketStream,
        tungstenite::protocol::{CloseFrame, Role, frame::coding::CloseCode},
    };

    #[test]
    fn media_ticket_and_proof_are_scoped_to_the_preview_route() {
        assert_eq!(TICKET_PATH, "/api/auth/websocket-ticket/media");
        let auth = ConnectionAuth::Dpop(crate::auth_dpop::DpopSession {
            key: Arc::new(crate::dpop::DpopKey::generate().unwrap()),
            access_token: "synthetic-access".into(),
            ws_base: Some("wss://rpc.invalid/ws".into()),
            connection_method: "relay",
        });
        let url = stream_url(
            "https://owner.invalid:8443",
            &auth,
            "thread / &",
            "tab / ?",
            false,
            "sample-ticket",
        )
        .unwrap();
        assert_eq!(url.host_str(), Some("owner.invalid"));
        assert_eq!(url.path(), STREAM_PATH);
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(query["threadId"], "thread / &");
        assert_eq!(query["tabId"], "tab / ?");
        assert_eq!(query["interactive"], "false");
        assert_eq!(query["wsTicket"], "sample-ticket");
        let proof = &query["dpop"];
        let claims: serde_json::Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(proof.split('.').nth(1).unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            claims["htu"],
            "https://owner.invalid:8443/api/preview-stream/ws"
        );
        assert_eq!(claims["htm"], "GET");
        assert_eq!(
            claims["ath"],
            URL_SAFE_NO_PAD.encode(<sha2::Sha256 as sha2::Digest>::digest(b"sample-ticket"))
        );
        assert!(!url.as_str().contains("synthetic-access"));
        let tunnel = media_socket_url(
            "https://owner.invalid:8443",
            &auth,
            "/api/preview/tunnel",
            "sample-ticket",
            &[("port", "4132")],
        )
        .unwrap();
        assert_eq!(tunnel.scheme(), "wss");
        assert_eq!(tunnel.host_str(), Some("owner.invalid"));
        let query: std::collections::HashMap<_, _> = tunnel.query_pairs().collect();
        assert_eq!(query["port"], "4132");
        assert_eq!(query["wsTicket"], "sample-ticket");
        let claims: serde_json::Value = serde_json::from_slice(
            &URL_SAFE_NO_PAD
                .decode(query["dpop"].split('.').nth(1).unwrap())
                .unwrap(),
        )
        .unwrap();
        assert_eq!(
            claims["htu"],
            "https://owner.invalid:8443/api/preview/tunnel"
        );
        assert!(!tunnel.as_str().contains("synthetic-access"));
        let hub = Hub {
            base: "https://owner.invalid:8443",
            auth: &auth,
            host: "attached",
            device: "sim",
            vendor: "serve-sim",
        };
        for method in [reqwest::Method::GET, reqwest::Method::POST] {
            let request = hub
                .signed_request(method.clone(), &["api", "screenshot"], &[], "sample-ticket")
                .unwrap()
                .build()
                .unwrap();
            assert!(!request.url().query_pairs().any(|(name, _)| name == "dpop"));
            let proof = request.headers()["dpop"].to_str().unwrap();
            let payload: serde_json::Value = serde_json::from_slice(
                &URL_SAFE_NO_PAD
                    .decode(proof.split('.').nth(1).unwrap())
                    .unwrap(),
            )
            .unwrap();
            assert_eq!(payload["htm"], method.as_str());
            assert_eq!(
                payload["htu"],
                "https://owner.invalid:8443/api/device-hub/vendor/serve-sim/api/screenshot"
            );
            assert_eq!(payload["ath"], claims["ath"]);
        }
    }

    #[test]
    fn device_media_urls_encode_each_path_segment() {
        let url = media_url(
            "https://owner.invalid:8443",
            &["api", "device-hub", "helper", "device / ?", "stream.mjpeg"],
            &[("device", "device / ?")],
            "ticket",
        )
        .unwrap();
        assert_eq!(
            url.path(),
            "/api/device-hub/helper/device%20%2F%20%3F/stream.mjpeg"
        );
        let query: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(query["device"], "device / ?");
        assert_eq!(query["wsTicket"], "ticket");
    }

    #[test]
    fn mjpeg_parser_returns_complete_jpegs_without_the_multipart_bytes() {
        let mut buffer = b"--frame\r\nContent-Type: image/jpeg\r\n\r\n".to_vec();
        buffer.extend_from_slice(&[0xff, 0xd8, 1, 2, 0xff, 0xd9]);
        buffer.extend_from_slice(b"\r\n--frame--");
        assert_eq!(
            take_jpeg(&mut buffer),
            Some(vec![0xff, 0xd8, 1, 2, 0xff, 0xd9])
        );
        assert!(take_jpeg(&mut buffer).is_none());
    }

    #[tokio::test]
    async fn wire_frames_ack_probes_and_jpegs_and_classify_close_codes() {
        for (code, expected) in [
            (4404, End::Closed),
            (4401, End::Unauthorized),
            (1012, End::Disconnected),
        ] {
            let (client, server) = tokio::io::duplex(16_384);
            let mut client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
            let mut server = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
            let (feed, mut receiver) = Feed::channel();
            let mut input = feed.take_input_receiver().unwrap();
            let mut received_frame = false;
            let (end, ()) = tokio::join!(
                receive_frames(&mut client, &feed, &mut input, &mut received_frame),
                async {
                    for bytes in [Vec::new(), b"invalid image".to_vec(), synthetic_jpeg()] {
                        server.send(Message::binary(bytes)).await.unwrap();
                        assert_eq!(server.next().await.unwrap().unwrap(), Message::text(ACK));
                    }
                    receiver.changed().await.unwrap();
                    let View::Frame(frame) = receiver.borrow_and_update().clone() else {
                        panic!("expected a decoded JPEG");
                    };
                    let size = frame.size(0);
                    assert_eq!((size.width.0, size.height.0), (16, 9));
                    server
                        .close(Some(CloseFrame {
                            code: CloseCode::from(code),
                            reason: "synthetic close".into(),
                        }))
                        .await
                        .unwrap();
                }
            );
            assert!(received_frame);
            assert_eq!(end, expected);
        }
    }

    #[tokio::test]
    #[cfg(target_os = "macos")]
    async fn device_video_decodes_hub_avcc_and_semu_frames() {
        use crate::connection::tests::{read_http_request, write_http_response};
        use tokio::io::AsyncWriteExt;
        // Two 64 x 64 baseline frames, a red IDR followed by a blue P-slice.
        let sps = hex::decode("6742c00ada109b011000000300100000030048f1226a").unwrap();
        let pps = hex::decode("68ce0fc8").unwrap();
        let red =
            hex::decode("6588843a118a000218f1c00040f63800087949c9c9d75d75d75d75d75d75e0").unwrap();
        let blue = hex::decode(concat!(
            "419a2015af0a4500011698a00022d31400045a6280008b4c500011698a00022d314000",
            "45a6280008b4c500011698a00022d31400045a6280008b4c500011698a00022d314000",
            "45a6280008b4c70001b5e8e00033af89f13e27cfe7f3f9fcfe7f3f9fcfe7f3f9fc"
        ))
        .unwrap();
        for platform in ["ios", "android"] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let (feed, mut receiver) = Feed::channel();
            feed.set_permission(true);
            let viewer = device(
                format!("http://{}", listener.local_addr().unwrap()),
                ConnectionAuth::Bearer("fixture".into()),
                "remote".into(),
                "device 1".into(),
                platform.into(),
                feed,
            );
            let serve = async {
                if platform == "android" {
                    let (mut ticket, _) = listener.accept().await.unwrap();
                    assert!(
                        read_http_request(&mut ticket)
                            .await
                            .starts_with("POST /api/auth/websocket-ticket/media ")
                    );
                    write_http_response(&mut ticket, 200, r#"{"ticket":"fixture"}"#).await;
                    drop(ticket);
                    let (mut probe, _) = listener.accept().await.unwrap();
                    assert!(
                        read_http_request(&mut probe)
                            .await
                            .contains("/serve-emu/api?device=device+1&")
                    );
                    write_http_response(&mut probe, 200, r#"{"stream":{"transport":"semu"}}"#)
                        .await;
                }
                let (mut ticket, _) = listener.accept().await.unwrap();
                assert!(
                    read_http_request(&mut ticket)
                        .await
                        .starts_with("POST /api/auth/websocket-ticket/media ")
                );
                write_http_response(&mut ticket, 200, r#"{"ticket":"fixture"}"#).await;
                drop(ticket);
                let (mut socket, _) = listener.accept().await.unwrap();
                let mut expect_pixel = async |channel: usize| {
                    let frame = receiver.wait_for(|v| matches!(v,View::Frame(frame) if frame.as_bytes(0).unwrap()[channel] > 230)).await.unwrap();
                    let View::Frame(frame) = &*frame else {
                        unreachable!()
                    };
                    let pixel = &frame.as_bytes(0).unwrap()[..4];
                    assert!(pixel[2 - channel] < 30 && pixel[1] < 30 && pixel[3] == 255);
                };
                if platform == "ios" {
                    let request = read_http_request(&mut socket).await;
                    assert!(request.starts_with("GET /api/device-hub/vendor/serve-sim/helper/device%201/stream.avcc?hostId=remote&"));
                    socket
                        .write_all(b"HTTP/1.1 200 OK\r\nConnection: close\r\n\r\n")
                        .await
                        .unwrap();
                    let chunk = |tag, bytes: &[u8]| {
                        [
                            ((bytes.len() + 1) as u32).to_be_bytes().as_slice(),
                            &[tag],
                            bytes,
                        ]
                        .concat()
                    };
                    let config = [
                        &[1, 66, 192, 10, 255, 225, 0, 22][..],
                        &sps,
                        &[1, 0, 4],
                        &pps,
                    ]
                    .concat();
                    let encoded = |tag, bytes: &[u8]| {
                        chunk(
                            tag,
                            &[&(bytes.len() as u32).to_be_bytes()[..], bytes].concat(),
                        )
                    };
                    let key = [chunk(1, &config), encoded(3, &blue), encoded(2, &red)].concat();
                    for fragment in key.chunks(3) {
                        socket.write_all(fragment).await.unwrap();
                    }
                    expect_pixel(2).await;
                    socket.write_all(&encoded(3, &blue)).await.unwrap();
                    expect_pixel(0).await;
                    socket.write_all(&chunk(7, b"{}")).await.unwrap();
                    receiver
                        .wait_for(|v| matches!(v, View::Ended("Device video closed.")))
                        .await
                        .unwrap();
                } else {
                    use tokio_tungstenite::tungstenite::handshake::server::Request;
                    let mut ws =
                        tokio_tungstenite::accept_hdr_async(socket, |req: &Request, response| {
                            let uri = req.uri();
                            assert_eq!(uri.path(), "/api/device-hub/vendor/serve-emu/ws");
                            for value in ["device=device+1", "hostId=remote", "frame-meta=1"] {
                                assert!(uri.query().unwrap().split('&').any(|part| part == value));
                            }
                            Ok(response)
                        })
                        .await
                        .unwrap();
                    let key = [
                        &b"SEMU\x01\x01"[..],
                        &[0; 10],
                        &[0, 0, 0, 1],
                        &sps,
                        &[0, 0, 0, 1],
                        &pps,
                        &[0, 0, 1],
                        &red,
                    ]
                    .concat();
                    ws.send(Message::binary(key)).await.unwrap();
                    expect_pixel(2).await;
                    ws.send(Message::binary([&[0, 0, 1][..], &blue].concat()))
                        .await
                        .unwrap();
                    expect_pixel(0).await;
                }
            };
            tokio::time::timeout(Duration::from_secs(8), async {
                tokio::pin!(viewer, serve);
                tokio::select! {
                    () = &mut viewer => serve.await,
                    () = &mut serve => {}
                }
            })
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    #[cfg(all(target_os = "macos", debug_assertions))]
    async fn device_webrtc_releases_the_capture_on_cancellation_and_denial() {
        use crate::connection::tests::{read_http_request, write_http_response};
        for platform in ["ios", "android"] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let (feed, mut frames) = Feed::channel();
            let viewer = tokio::spawn(device(
                format!("http://{}", listener.local_addr().unwrap()),
                ConnectionAuth::Bearer("fixture".into()),
                "remote".into(),
                "device 1".into(),
                platform.into(),
                feed,
            ));
            let next = || async {
                let (mut ticket, _) = listener.accept().await.unwrap();
                assert!(
                    read_http_request(&mut ticket)
                        .await
                        .starts_with("POST /api/auth/websocket-ticket/media ")
                );
                write_http_response(&mut ticket, 200, r#"{"ticket":"fixture"}"#).await;
                drop(ticket);
                let (mut socket, _) = listener.accept().await.unwrap();
                let request = read_http_request(&mut socket).await;
                assert!(request.contains("hostId=remote"));
                (socket, request)
            };
            tokio::time::timeout(Duration::from_secs(30), async {
                let ios = platform == "ios";
                if ios {
                    let (mut socket, request) = next().await;
                    assert!(request.contains("/stream.avcc?"));
                    write_http_response(
                        &mut socket,
                        409,
                        r#"{"error":"stream_transport_locked","transport":"webrtc"}"#,
                    )
                    .await;
                }
                let (mut socket, request) = next().await;
                assert!(request.contains("/api?device=device+1&"));
                write_http_response(
                    &mut socket,
                    200,
                    r#"{"streamSettings":{"transport":"webrtc"}}"#,
                )
                .await;
                let path = if ios {
                    "serve-sim/helper/device%201/webrtc"
                } else {
                    "serve-emu/webrtc"
                };
                let (mut offer, request) = next().await;
                assert!(request.starts_with(&format!("POST /api/device-hub/vendor/{path}/offer?")));
                assert_eq!(request.contains("device=device+1"), !ios);
                let data: serde_json::Value =
                    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
                assert_eq!(data["codec"], "h264");
                let sdp = data["sdp"].as_str().unwrap();
                assert!(
                    sdp.contains("m=video")
                        && sdp.contains("a=recvonly")
                        && !sdp.contains("m=audio")
                );
                let id = data["sessionId"].as_str().unwrap();
                assert!(id.len() == 36 && id.as_bytes()[14] == b'4');
                if ios {
                    drop(frames);
                } else {
                    write_http_response(&mut offer, 403, "").await;
                    frames
                        .wait_for(|v| matches!(v, View::Ended("Device video access was denied.")))
                        .await
                        .unwrap();
                }
                viewer.await.unwrap();
                let (mut close, request) = next().await;
                assert!(request.starts_with(&format!("POST /api/device-hub/vendor/{path}/close?")));
                let close_body: serde_json::Value =
                    serde_json::from_str(request.split_once("\r\n\r\n").unwrap().1).unwrap();
                assert!(close_body["sessionId"] == id);
                write_http_response(&mut close, 200, "{}").await;
            })
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    async fn device_preview_uses_hub_png_frames_and_stops_on_denial() {
        use crate::connection::tests::{read_http_request, write_http_response};
        use tokio::io::AsyncWriteExt;
        for (platform, vendor, refusal) in [
            ("android", "serve-emu", None),
            ("ios", "serve-sim", Some(409)),
            ("ios", "serve-sim", Some(403)),
        ] {
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let (feed, mut receiver) = Feed::channel();
            let viewer = device(
                format!("http://{}", listener.local_addr().unwrap()),
                ConnectionAuth::Bearer("fixture".into()),
                "remote".into(),
                "device 1".into(),
                platform.into(),
                feed,
            );
            let serve = async {
                let next = || async {
                    let (mut http, _) = listener.accept().await.unwrap();
                    assert!(
                        read_http_request(&mut http)
                            .await
                            .starts_with("POST /api/auth/websocket-ticket/media ")
                    );
                    write_http_response(&mut http, 200, r#"{"ticket":"fixture"}"#).await;
                    drop(http);
                    let (mut socket, _) = listener.accept().await.unwrap();
                    let request = read_http_request(&mut socket).await;
                    assert!(request.contains("hostId=remote"));
                    (socket, request)
                };
                #[cfg(target_os = "macos")]
                if platform == "android" {
                    let (mut socket, request) = next().await;
                    assert!(request.contains("/serve-emu/api?device=device+1&"));
                    write_http_response(&mut socket, 404, "").await;
                }
                if let Some(status) = refusal {
                    #[cfg(target_os = "macos")]
                    {
                        let (mut socket, request) = next().await;
                        assert!(request.contains("/serve-sim/helper/device%201/stream.avcc?"));
                        if status == 409 {
                            write_http_response(&mut socket, 409, r#"{"error":"busy"}"#).await;
                        } else {
                            write_http_response(&mut socket, 404, "").await;
                        }
                    }
                    let (mut socket, request) = next().await;
                    assert!(request.contains("/serve-sim/helper/device%201/stream.mjpeg?"));
                    write_http_response(&mut socket, status, "").await;
                    if status == 403 {
                        receiver
                            .wait_for(|v| {
                                matches!(v, View::Ended("Device video access was denied."))
                            })
                            .await
                            .unwrap();
                        return;
                    }
                }
                let (mut socket, request) = next().await;
                assert!(request.starts_with("POST "));
                assert!(
                    request.contains(&format!("/vendor/{vendor}/api/screenshot?device=device+1&"))
                );
                let mut png = Cursor::new(Vec::new());
                image::RgbaImage::from_pixel(2, 2, image::Rgba([190, 20, 15, 255]))
                    .write_to(&mut png, image::ImageFormat::Png)
                    .unwrap();
                let bytes = png.into_inner();
                socket.write_all(format!("HTTP/1.1 200 OK\r\nContent-Type: image/png\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",bytes.len()).as_bytes()).await.unwrap();
                socket.write_all(&bytes).await.unwrap();
                let frame = receiver
                    .wait_for(|v| matches!(v, View::Frame(_) | View::Ended(_)))
                    .await
                    .unwrap();
                let View::Frame(frame) = &*frame else {
                    panic!("expected a decoded PNG frame")
                };
                assert_eq!(&frame.as_bytes(0).unwrap()[..4], &[15, 20, 190, 255]);
            };
            tokio::time::timeout(Duration::from_secs(5), async {
                tokio::pin!(viewer, serve);
                tokio::select! {
                    () = &mut viewer => serve.await,
                    () = &mut serve => {}
                }
            })
            .await
            .unwrap();
        }
    }

    #[tokio::test]
    async fn loopback_viewer_obeys_control_changes_without_replacing_frames() {
        use crate::connection::tests::{read_http_request, write_http_response};
        use serde_json::json;
        use tokio_tungstenite::tungstenite::handshake::server::Request;

        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let (feed, mut receiver) = Feed::channel();
        feed.set_permission(true);
        let viewer = view(
            format!("http://{}", listener.local_addr().unwrap()),
            ConnectionAuth::Bearer("synthetic-viewer".into()),
            "thread / 1".into(),
            "tab & 2".into(),
            true,
            feed.clone(),
        );
        let exercise = async {
            let (mut http, _) = listener.accept().await.unwrap();
            let request = read_http_request(&mut http).await;
            assert!(request.starts_with("POST /api/auth/websocket-ticket/media HTTP/1.1"));
            assert!(
                request.lines().any(|line| line.eq_ignore_ascii_case("authorization: Bearer synthetic-viewer"))
            );
            write_http_response(&mut http, 200, r#"{"ticket":"fixture"}"#).await;
            drop(http);

            let (socket, _) = listener.accept().await.unwrap();
            let mut server =
                tokio_tungstenite::accept_hdr_async(socket, |request: &Request, response| {
                    assert_eq!(request.uri().path(), "/api/preview-stream/ws");
                    let query: std::collections::HashMap<_, _> =
                        url::form_urlencoded::parse(request.uri().query().unwrap().as_bytes())
                            .collect();
                    assert_eq!(query["threadId"], "thread / 1");
                    assert_eq!(query["tabId"], "tab & 2");
                    assert_eq!(query["interactive"], "true");
                    assert_eq!(query["wsTicket"], "fixture");
                    assert!(!request.headers().contains_key("authorization"));
                    Ok(response)
                })
                .await
                .unwrap();
            let viewport = r#"{"type":"viewport","width":1280,"height":720}"#;
            server.send(Message::text(viewport)).await.unwrap();
            for bytes in [Vec::new(), synthetic_jpeg()] {
                server.send(Message::binary(bytes)).await.unwrap();
                assert_eq!(
                    server.next().await.unwrap().unwrap(),
                    Message::text(r#"{"type":"ack"}"#)
                );
            }
            let View::Frame(frame) = receiver
                .wait_for(|view| matches!(view, View::Frame(_)))
                .await
                .unwrap()
                .clone()
            else {
                unreachable!()
            };
            assert_eq!(
                feed.input_handle().viewport(),
                Some(PreviewViewport {
                    width: 1280,
                    height: 720
                })
            );
            let [blue, green, red, alpha, ..] = *frame.as_bytes(0).unwrap() else {
                panic!("expected a BGRA pixel");
            };
            assert!(red > green && green > blue && alpha == 255);
            let wheel = Input::Wheel {
                x: 320.,
                y: 180.,
                delta_x: 0.,
                delta_y: 40.,
                modifiers: 0,
            };
            for (generation, controller, allowed) in [
                (3, "agent", true),
                (4, "you", true),
                (5, "another-viewer", false),
            ] {
                let control = json!({
                    "type": "control",
                    "controller": controller,
                    "canOperate": allowed,
                    "generation": generation,
                    "dialog": null,
                });
                server
                    .send(Message::text(control.to_string()))
                    .await
                    .unwrap();
                receiver.changed().await.unwrap();
                assert!(
                    matches!(&*receiver.borrow(), View::Frame(current) if Arc::ptr_eq(current, &frame))
                );
                let state = feed.control().unwrap();
                assert_eq!(state.generation, generation);
                assert_eq!(state.controller, controller);
                assert_eq!(state.can_operate, allowed);
                let expected = match controller {
                    "agent" => {
                        assert!(feed.enqueue_input(wheel.clone()).is_none());
                        feed.enqueue_input(Input::TakeControl).unwrap();
                        json!({"type": "takeControl"})
                    }
                    "you" => {
                        feed.enqueue_input(wheel.clone()).unwrap();
                        json!({"type": "wheel", "x": 320., "y": 180., "deltaX": 0., "deltaY": 40., "modifiers": 0})
                    }
                    _ => {
                        assert!(feed.enqueue_input(wheel.clone()).is_none());
                        assert!(feed.enqueue_input(Input::TakeControl).is_none());
                        continue;
                    }
                };
                let message = server.next().await.unwrap().unwrap();
                let actual: serde_json::Value =
                    serde_json::from_str(message.to_text().unwrap()).unwrap();
                assert_eq!(actual, expected);
            }
            server
                .close(Some(CloseFrame {
                    code: CloseCode::from(4404),
                    reason: "done".into(),
                }))
                .await
                .unwrap();
        };
        tokio::time::timeout(Duration::from_secs(15), async {
            tokio::join!(viewer, exercise)
        })
        .await
        .expect("loopback preview completed");
        assert!(matches!(&*receiver.borrow(), View::Ended(label) if *label == End::Closed.label()));
        assert!(feed.control().is_none());
        assert!(feed.enqueue_input(Input::TakeControl).is_none());
    }

    #[test]
    fn input_protocol_json_matches_the_web_client() {
        assert_eq!(
            Input::Mouse {
                action: MouseAction::Down,
                x: 12.5,
                y: 30.,
                button: MouseButton::Left,
                buttons: 1,
                click_count: 2,
                modifiers: 9,
            }
            .to_json(),
            serde_json::json!({
                "type": "mouse",
                "action": "down",
                "x": 12.5,
                "y": 30.,
                "button": "left",
                "buttons": 1,
                "clickCount": 2,
                "modifiers": 9,
            })
        );
        assert_eq!(
            Input::Wheel {
                x: 1.,
                y: 2.,
                delta_x: -3.,
                delta_y: 40.,
                modifiers: 0,
            }
            .to_json(),
            serde_json::json!({
                "type": "wheel",
                "x": 1.,
                "y": 2.,
                "deltaX": -3.,
                "deltaY": 40.,
                "modifiers": 0,
            })
        );
        assert_eq!(
            Input::Key {
                action: KeyAction::Down,
                key: "A".into(),
                code: "KeyA".into(),
                key_code: Some(65),
                text: Some("A".into()),
                modifiers: 8,
            }
            .to_json(),
            serde_json::json!({
                "type": "key",
                "action": "down",
                "key": "A",
                "code": "KeyA",
                "keyCode": 65,
                "text": "A",
                "modifiers": 8,
            })
        );
        assert_eq!(
            Input::TakeControl.to_json(),
            serde_json::json!({ "type": "takeControl" })
        );
        assert_eq!(
            Input::ReleaseControl.to_json(),
            serde_json::json!({ "type": "releaseControl" })
        );
    }

    fn ready_input_feed() -> Feed {
        let (feed, _receiver) = Feed::channel();
        feed.bind_tab("tab-1");
        feed.set_active(true);
        feed.set_permission(true);
        feed.publish_control(PreviewControl {
            can_operate: true,
            controller: "you".into(),
            generation: 7,
        });
        feed
    }

    #[test]
    fn queued_input_requires_current_permission_control_tab_and_session() {
        let feed = ready_input_feed();
        let mouse = Input::Mouse {
            action: MouseAction::Move,
            x: 1.,
            y: 2.,
            button: MouseButton::None,
            buttons: 0,
            click_count: 0,
            modifiers: 0,
        };
        let queued = feed.enqueue_input(mouse.clone()).expect("allowed input");
        assert!(feed.input_allowed(&queued));

        feed.set_permission(false);
        assert!(!feed.input_allowed(&queued));
        assert!(feed.enqueue_input(mouse.clone()).is_none());
        feed.set_permission(true);
        // The permission loss invalidated the old queue even though the grant returned.
        assert!(!feed.input_allowed(&queued));

        let queued = feed.enqueue_input(mouse.clone()).expect("re-granted input");
        feed.publish_control(PreviewControl {
            can_operate: true,
            controller: "agent".into(),
            generation: 8,
        });
        assert!(!feed.input_allowed(&queued));
        assert!(feed.enqueue_input(mouse.clone()).is_none());
        assert!(feed.enqueue_input(Input::TakeControl).is_some());
        assert!(feed.enqueue_input(Input::ReleaseControl).is_none());

        feed.publish_control(PreviewControl {
            can_operate: true,
            controller: "you".into(),
            generation: 9,
        });
        let queued = feed.enqueue_input(mouse.clone()).expect("retaken control");
        feed.advance_session();
        assert!(!feed.input_allowed(&queued));

        let queued = feed.enqueue_input(mouse).expect("new session input");
        feed.deactivate();
        assert!(!feed.input_allowed(&queued));
        assert!(feed.enqueue_input(Input::TakeControl).is_none());
    }

    #[tokio::test]
    async fn a_full_input_queue_cannot_leave_the_socket_with_a_missing_key_release() {
        let (client, _server) = tokio::io::duplex(1024);
        let mut client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let feed = ready_input_feed();
        let mut input = feed.take_input_receiver().unwrap();
        let movement = Input::Mouse {
            action: MouseAction::Move,
            x: 1.,
            y: 2.,
            button: MouseButton::None,
            buttons: 0,
            click_count: 0,
            modifiers: 0,
        };
        for _ in 0..INPUT_CAPACITY {
            assert!(feed.enqueue_input(movement.clone()).is_some());
        }
        assert!(feed.enqueue_input(movement).is_none());
        assert!(feed.control().is_some());
        assert!(
            feed.enqueue_input(Input::Key {
                action: KeyAction::Up,
                key: "a".into(),
                code: "KeyA".into(),
                key_code: None,
                text: None,
                modifiers: 0,
            })
            .is_none()
        );
        assert!(feed.control().is_none());
        let mut received_frame = false;
        assert_eq!(
            receive_frames(&mut client, &feed, &mut input, &mut received_frame).await,
            End::Disconnected
        );
    }

    #[tokio::test]
    async fn allowed_input_is_serialized_to_the_existing_protocol() {
        let (client, server) = tokio::io::duplex(16_384);
        let mut client = WebSocketStream::from_raw_socket(client, Role::Client, None).await;
        let mut server = WebSocketStream::from_raw_socket(server, Role::Server, None).await;
        let feed = ready_input_feed();
        let mut input = feed.take_input_receiver().unwrap();
        feed.enqueue_input(Input::Mouse {
            action: MouseAction::Down,
            x: 12.5,
            y: 30.,
            button: MouseButton::Left,
            buttons: 1,
            click_count: 1,
            modifiers: 0,
        })
        .unwrap();
        feed.enqueue_input(Input::Wheel {
            x: 12.5,
            y: 30.,
            delta_x: 0.,
            delta_y: 40.,
            modifiers: 0,
        })
        .unwrap();
        feed.enqueue_input(Input::Key {
            action: KeyAction::Down,
            key: "A".into(),
            code: "KeyA".into(),
            key_code: Some(65),
            text: Some("A".into()),
            modifiers: 8,
        })
        .unwrap();
        let mut received_frame = false;
        let expected = [
            serde_json::json!({
                "type": "mouse",
                "action": "down",
                "x": 12.5,
                "y": 30.,
                "button": "left",
                "buttons": 1,
                "clickCount": 1,
                "modifiers": 0,
            }),
            serde_json::json!({
                "type": "wheel",
                "x": 12.5,
                "y": 30.,
                "deltaX": 0.,
                "deltaY": 40.,
                "modifiers": 0,
            }),
            serde_json::json!({
                "type": "key",
                "action": "down",
                "key": "A",
                "code": "KeyA",
                "keyCode": 65,
                "text": "A",
                "modifiers": 8,
            }),
        ];
        let (end, ()) = tokio::join!(
            receive_frames(&mut client, &feed, &mut input, &mut received_frame),
            async {
                for expected in expected {
                    let Message::Text(text) = server.next().await.unwrap().unwrap() else {
                        panic!("expected a protocol text message");
                    };
                    let actual: serde_json::Value = serde_json::from_str(text.as_str()).unwrap();
                    assert_eq!(actual, expected);
                }
                server
                    .close(Some(CloseFrame {
                        code: CloseCode::from(4404),
                        reason: "done".into(),
                    }))
                    .await
                    .unwrap();
            }
        );
        assert_eq!(end, End::Closed);
    }
}
