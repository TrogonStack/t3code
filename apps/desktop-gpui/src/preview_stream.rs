use crate::auth::{ConnectionAuth, TicketResult};
use futures_util::{Sink, SinkExt, Stream, StreamExt};
use gpui::RenderImage;
use std::{
    io::Cursor,
    sync::{Arc, LazyLock},
    time::Duration,
};
use tokio::sync::watch;
use tokio_tungstenite::tungstenite::{Error, Message, protocol::WebSocketConfig};

const TICKET_PATH: &str = "/api/auth/websocket-ticket/media";
const STREAM_PATH: &str = "/api/preview-stream/ws";
const SOCKET_LIMIT: usize = 8 * 1024 * 1024;
const ACK: &str = r#"{"type":"ack"}"#;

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
pub struct Feed(watch::Sender<View>);

impl PartialEq for Feed {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_channel(&other.0)
    }
}
impl Eq for Feed {}

impl Feed {
    pub fn channel() -> (Self, watch::Receiver<View>) {
        let (tx, rx) = watch::channel(View::Connecting);
        (Self(tx), rx)
    }

    pub fn publish(&self, view: View) {
        self.0.send_replace(view);
    }
}

pub async fn view(base: String, auth: ConnectionAuth, thread: String, tab: String, feed: Feed) {
    let run = async {
        let mut delay = Duration::from_millis(500);
        loop {
            let mut received_frame = false;
            let ended = match tokio::time::timeout(
                Duration::from_secs(8),
                connect(&base, &auth, &thread, &tab),
            )
            .await
            {
                Ok(Ok(mut socket)) => {
                    feed.publish(View::Waiting);
                    receive_frames(&mut socket, &feed, &mut received_frame).await
                }
                Ok(Err(end)) => end,
                Err(_) => End::Disconnected,
            };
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
        _ = feed.0.closed() => {}
        _ = run => {}
    }
}

async fn connect(
    base: &str,
    auth: &ConnectionAuth,
    thread: &str,
    tab: &str,
) -> Result<impl Stream<Item = Result<Message, Error>> + Sink<Message, Error = Error> + Unpin, End>
{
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
    let url = stream_url(base, auth, thread, tab, &ticket)?;
    let config = WebSocketConfig::default()
        .max_frame_size(Some(SOCKET_LIMIT))
        .max_message_size(Some(SOCKET_LIMIT));
    let (socket, _) =
        tokio_tungstenite::connect_async_with_config(url.as_str(), Some(config), false)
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

fn stream_url(
    base: &str,
    auth: &ConnectionAuth,
    thread: &str,
    tab: &str,
    ticket: &str,
) -> Result<reqwest::Url, End> {
    // Media uses the environment's HTTP origin, even when its RPC socket has a separate route.
    let mut url = reqwest::Url::parse(base).map_err(|_| End::Unavailable)?;
    let scheme = match url.scheme() {
        "https" => "wss",
        "http" => "ws",
        _ => return Err(End::Unavailable),
    };
    url.set_scheme(scheme).map_err(|_| End::Unavailable)?;
    url.set_path(STREAM_PATH);
    url.set_query(None);
    url.set_fragment(None);
    url.query_pairs_mut().extend_pairs([
        ("threadId", thread),
        ("tabId", tab),
        ("interactive", "false"),
        ("maxWidth", "1600"),
        ("maxHeight", "1000"),
        ("wsTicket", ticket),
    ]);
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
    received_frame: &mut bool,
) -> End {
    while let Some(Ok(message)) = socket.next().await {
        match message {
            Message::Binary(jpeg) => {
                // The empty latency probe uses the same acknowledgment as a JPEG.
                if socket.send(Message::text(ACK)).await.is_err() {
                    break;
                }
                if !jpeg.is_empty()
                    && let Ok(Some(frame)) =
                        tokio::task::spawn_blocking(move || decode(&jpeg)).await
                {
                    *received_frame = true;
                    feed.publish(View::Frame(frame));
                }
            }
            Message::Ping(_) => {
                if socket.flush().await.is_err() {
                    break;
                }
            }
            Message::Close(frame) => {
                let _ = socket.flush().await;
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
    End::Disconnected
}

fn decode(bytes: &[u8]) -> Option<Arc<RenderImage>> {
    let mut reader = image::ImageReader::with_format(Cursor::new(bytes), image::ImageFormat::Jpeg);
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
            let mut received_frame = false;
            let (end, ()) = tokio::join!(
                receive_frames(&mut client, &feed, &mut received_frame),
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
}
