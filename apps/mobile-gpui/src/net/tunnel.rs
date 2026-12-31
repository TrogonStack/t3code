//! A SOCKS proxy on this device that reaches the environment's own localhost pages.
use super::thread_calls::{Answer, Failure};
use super::*;
use std::{io, net::Ipv4Addr, sync::Arc};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::task::JoinSet;
use tokio_tungstenite::connect_async_with_config;
use tokio_tungstenite::tungstenite::{Error, protocol::WebSocketConfig};
use url::Host;

/// iOS never sends a loopback address to a proxy, so pages load under this name instead.
/// It is as long as the real one, so swapping them keeps every length in the traffic.
const STAND_IN: &[u8; 9] = b"t3lo.test";
const LOCAL: &[u8; 9] = b"localhost";
const BUFFER: usize = 64 * 1024;
const LARGEST: usize = 16 * 1024 * 1024;
const PATIENCE: Duration = Duration::from_secs(15);

const SUCCEEDED: u8 = 0;
const FAILED: u8 = 1;
const NOT_ALLOWED: u8 = 2;
const COMMAND_NOT_SUPPORTED: u8 = 7;
const ADDRESS_NOT_SUPPORTED: u8 = 8;

type Socket = tokio_tungstenite::WebSocketStream<tokio_tungstenite::MaybeTlsStream<TcpStream>>;

struct Way {
    base: String,
    token: String,
    ticket: tokio::sync::Mutex<Option<(Instant, String)>>,
    reply: Sender<Answer>,
}

impl Way {
    async fn ticket(&self) -> Option<String> {
        let mut held = self.ticket.lock().await;
        if let Some((minted, ticket)) = &*held
            && minted.elapsed() < Duration::from_secs(60)
        {
            return Some(ticket.clone());
        }
        let client = auth::http_client();
        let minted = auth::issue_ws_ticket_for(&client, &self.base, &self.token, "media");
        let ticket = tokio::time::timeout(Duration::from_secs(10), minted)
            .await
            .ok()?
            .ok()?;
        *held = Some((Instant::now(), ticket.clone()));
        Some(ticket)
    }

    /// Why the environment could not be reached, or nothing once a page got through.
    fn tell(&self, cause: Option<&str>) {
        let _ = self.reply.try_send(Ok(json!({ "cause": cause })));
    }

    async fn upgrade(&self, port: u16) -> Result<Socket, &'static str> {
        let ticket = self.ticket().await.ok_or("environment")?;
        let mut address = url::Url::parse(&format!("{}/api/preview/tunnel", self.base))
            .map_err(|_| "environment")?;
        let scheme = if address.scheme() == "https" {
            "wss"
        } else {
            "ws"
        };
        address.set_scheme(scheme).map_err(|()| "environment")?;
        address
            .query_pairs_mut()
            .append_pair("wsTicket", &ticket)
            .append_pair("port", &port.to_string());
        let config = WebSocketConfig::default()
            .max_frame_size(Some(LARGEST))
            .max_message_size(Some(LARGEST));
        let opened = connect_async_with_config(address.as_str(), Some(config), true);
        match tokio::time::timeout(PATIENCE, opened).await {
            Ok(Ok((socket, _))) => Ok(socket),
            Ok(Err(Error::Http(response))) => {
                let refused = response.headers().contains_key("x-t3-tunnel-port-refused");
                Err(cause(response.status().as_u16(), refused))
            }
            _ => Err("environment"),
        }
    }
}

/// The environment marks a port nothing listens on. A server from before the tunnel answers like
/// any other page, and anything else means the environment is out of reach.
fn cause(status: u16, refused: bool) -> &'static str {
    match status {
        _ if refused => "port",
        200..300 | 404 => "outdated",
        _ => "environment",
    }
}

/// Serves until the receiver of its answers is dropped. The first answer names the port.
pub(super) async fn serve(base: String, token: String, port: u16, reply: Sender<Answer>) {
    let mut tries = 0;
    let listener = loop {
        match TcpListener::bind((Ipv4Addr::LOCALHOST, port)).await {
            Ok(listener) => break listener,
            Err(_) if tries < 4 => {
                tries += 1;
                tokio::time::sleep(Duration::from_millis(500)).await;
            }
            Err(error) => {
                let _ = reply.try_send(Err(Failure {
                    message: error.to_string(),
                    ..Failure::default()
                }));
                return;
            }
        }
    };
    let Ok(address) = listener.local_addr() else {
        return;
    };
    let _ = reply.try_send(Ok(json!({ "port": address.port() })));
    let way = Arc::new(Way {
        base,
        token,
        ticket: Default::default(),
        reply: reply.clone(),
    });
    let mut pages = JoinSet::new();
    loop {
        tokio::select! {
            biased;
            _ = reply.closed() => break,
            Some(_) = pages.join_next(), if !pages.is_empty() => {}
            accepted = listener.accept() => match accepted {
                Ok((page, _)) => {
                    let way = way.clone();
                    pages.spawn(async move { carry(page, &way).await });
                }
                Err(error) if error.kind() == io::ErrorKind::ConnectionAborted => {}
                Err(_) => break,
            }
        }
    }
}

async fn answer(page: &mut TcpStream, code: u8) -> io::Result<()> {
    page.write_all(&[5, code, 0, 1, 0, 0, 0, 0, 0, 0]).await
}

async fn carry(mut page: TcpStream, way: &Way) -> io::Result<()> {
    let wanted = tokio::time::timeout(Duration::from_secs(10), requested(&mut page));
    let Some(port) = wanted.await?? else {
        return Ok(());
    };
    match way.upgrade(port).await {
        Ok(socket) => {
            way.tell(None);
            answer(&mut page, SUCCEEDED).await?;
            pump(page, socket).await;
            Ok(())
        }
        Err(cause) => {
            way.tell(Some(cause));
            answer(&mut page, FAILED).await
        }
    }
}

/// Reads the handshake and gives the port asked for, or refuses what is not a loopback page.
async fn requested(page: &mut TcpStream) -> io::Result<Option<u16>> {
    let version = page.read_u8().await?;
    let mut methods = vec![0; page.read_u8().await? as usize];
    page.read_exact(&mut methods).await?;
    if version != 5 || !methods.contains(&0) {
        page.write_all(&[5, 0xff]).await?;
        return Ok(None);
    }
    page.write_all(&[5, 0]).await?;
    let mut header = [0; 4];
    page.read_exact(&mut header).await?;
    let [5, 1, 0, kind] = header else {
        answer(page, COMMAND_NOT_SUPPORTED).await?;
        return Ok(None);
    };
    let host = match kind {
        1 => Host::Ipv4(page.read_u32().await?.into()),
        4 => Host::Ipv6(page.read_u128().await?.into()),
        3 => {
            let mut name = vec![0; page.read_u8().await? as usize];
            page.read_exact(&mut name).await?;
            Host::Domain(String::from_utf8_lossy(&name).into_owned())
        }
        _ => {
            answer(page, ADDRESS_NOT_SUPPORTED).await?;
            return Ok(None);
        }
    };
    let port = page.read_u16().await?;
    if is_local(&host) {
        return Ok(Some(port));
    }
    answer(page, NOT_ALLOWED).await?;
    Ok(None)
}

fn is_local(host: &Host) -> bool {
    match host {
        Host::Domain(name) => {
            let name = name.trim_end_matches('.').to_ascii_lowercase();
            name.as_bytes() == STAND_IN
                || name == "localhost"
                || name.ends_with(".localhost")
                || name
                    .parse()
                    .is_ok_and(|ip: std::net::IpAddr| ip.is_loopback())
        }
        Host::Ipv4(ip) => ip.is_loopback(),
        Host::Ipv6(ip) => ip.is_loopback(),
    }
}

/// Renames the host in each piece of plain traffic. Encrypted traffic passes untouched.
struct Rename {
    from: &'static [u8; 9],
    to: &'static [u8; 9],
}

impl Rename {
    fn apply(&self, data: &mut [u8]) {
        let mut at = 0;
        while let Some(found) = data.get(at..).and_then(|rest| {
            rest.windows(self.from.len())
                .position(|part| part == self.from)
        }) {
            at += found;
            if let Some(name) = data.get_mut(at..at + self.to.len()) {
                name.copy_from_slice(self.to);
            }
            at += self.to.len();
        }
    }
}

async fn pump(mut page: TcpStream, socket: Socket) {
    let (mut reader, mut writer) = page.split();
    let (mut sink, mut stream) = socket.split();
    let encrypted = std::sync::OnceLock::new();
    let upload = async {
        let mut buffer = vec![0; BUFFER];
        while let Ok(count @ 1..) = reader.read(&mut buffer).await {
            let Some(data) = buffer.get_mut(..count) else {
                break;
            };
            if !encrypted.get_or_init(|| data.first() == Some(&0x16)) {
                let rename = Rename {
                    from: STAND_IN,
                    to: LOCAL,
                };
                rename.apply(data);
            }
            if sink.send(Message::binary(data.to_vec())).await.is_err() {
                break;
            }
        }
    };
    let download = async {
        while let Some(Ok(message)) = stream.next().await {
            let mut data = match message {
                Message::Binary(data) => data.to_vec(),
                Message::Ping(_) | Message::Pong(_) => continue,
                _ => break,
            };
            if encrypted.get() != Some(&true) {
                let rename = Rename {
                    from: LOCAL,
                    to: STAND_IN,
                };
                rename.apply(&mut data);
            }
            if writer.write_all(&data).await.is_err() {
                break;
            }
        }
    };
    tokio::select! {
        _ = upload => {}
        _ = download => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn only_loopback_pages_pass_and_the_listener_stops_with_its_owner() {
        let (reply, answers) = async_channel::unbounded();
        let server = tokio::spawn(serve("http://127.0.0.1:1".into(), String::new(), 0, reply));
        let port = answers.recv().await.unwrap().ok().unwrap()["port"]
            .as_u64()
            .unwrap() as u16;
        let ask = |host: &'static str| async move {
            let mut page = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .unwrap();
            let mut hello = vec![5, 1, 0, 5, 1, 0, 3, host.len() as u8];
            hello.extend(host.as_bytes());
            hello.extend(3000u16.to_be_bytes());
            page.write_all(&hello).await.unwrap();
            let mut answer = [0; 12];
            page.read_exact(&mut answer).await.unwrap();
            answer[3]
        };
        assert_eq!(ask("example.com").await, NOT_ALLOWED);
        assert_eq!(ask("t3lo.test").await, FAILED);
        let told = answers.recv().await.unwrap().ok().unwrap();
        assert_eq!(told["cause"], "environment");
        drop(answers);
        server.await.unwrap();
        assert!(
            TcpStream::connect((Ipv4Addr::LOCALHOST, port))
                .await
                .is_err()
        );
    }

    #[test]
    fn traffic_keeps_its_length_when_the_host_is_renamed() {
        let mut data = b"Host: t3lo.test:3000 t3lo.testt3lo.test t3lo.tes".to_vec();
        let rename = Rename {
            from: STAND_IN,
            to: LOCAL,
        };
        rename.apply(&mut data);
        assert_eq!(data, b"Host: localhost:3000 localhostlocalhost t3lo.tes");
        assert_eq!(cause(502, true), "port");
        assert_eq!(cause(404, false), "outdated");
        assert_eq!(cause(502, false), "environment");
    }
}
