//! Fixed SOCKS5 proxy for a single remote preview. Chromium must use <-loopback> with
//! no direct bypass, so the same routing decision applies to navigation, HMR and assets.

mod owner;
mod socks;

use futures_util::{SinkExt, StreamExt};
use std::{io, net::Ipv4Addr, sync::Arc, time::Duration};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::{TcpListener, TcpStream},
    sync::oneshot,
    task::{JoinHandle, JoinSet},
    time::timeout,
};
use tokio_tungstenite::{
    MaybeTlsStream, WebSocketStream, connect_async_with_config,
    tungstenite::{Message, protocol::WebSocketConfig},
};
use url::Url;

const MAX_CONNECTIONS: usize = 64;
const BUFFER_SIZE: usize = 32 * 1024;

pub(crate) struct PreviewTunnel {
    port: u16,
    stop: oneshot::Sender<()>,
    task: JoinHandle<()>,
}

impl PreviewTunnel {
    /// The owning connection mints a fresh media URL for each loopback CONNECT.
    pub(crate) async fn bind<F, Fut>(access: F) -> io::Result<Self>
    where
        F: Fn(u16) -> Fut + Send + Sync + 'static,
        Fut: Future<Output = Result<Url, String>> + Send + 'static,
    {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let (stop, mut stopped) = oneshot::channel();
        let access = Arc::new(access);
        let task = tokio::spawn(async move {
            let mut connections = JoinSet::new();
            loop {
                tokio::select! {
                    biased;
                    // Dropping PreviewTunnel also closes the sender.
                    _ = &mut stopped => break,
                    Some(_) = connections.join_next(), if !connections.is_empty() => {}
                    accepted = listener.accept() => {
                        let client = match accepted {
                            Ok((client, _)) => client,
                            Err(err) if err.kind() == io::ErrorKind::ConnectionAborted => continue,
                            Err(_) => break,
                        };
                        if connections.len() < MAX_CONNECTIONS {
                            let access = access.clone();
                            connections.spawn(async move {
                                let _ = serve(client, &*access).await;
                            });
                        }
                    }
                }
            }
            drop(listener);
            connections.shutdown().await;
        });
        Ok(Self { port, stop, task })
    }

    pub(crate) fn port(&self) -> u16 {
        self.port
    }

    pub(crate) async fn close(self) {
        let _ = self.stop.send(());
        let _ = self.task.await;
    }
}

async fn serve<Fut>(mut client: TcpStream, access: &impl Fn(u16) -> Fut) -> io::Result<()>
where
    Fut: Future<Output = Result<Url, String>>,
{
    if !matches!(
        timeout(Duration::from_secs(5), owner::is_current_user(&client)).await,
        Ok(true)
    ) {
        return client.write_all(&[5, 0xff]).await;
    }
    let Some(route) = timeout(Duration::from_secs(10), socks::request(&mut client)).await?? else {
        return Ok(());
    };
    match route {
        socks::Route::Tunnel(port) => {
            let Some(socket) = upgrade(access(port)).await else {
                return socks::reply(&mut client, socks::FAILURE).await;
            };
            socks::reply(&mut client, socks::SUCCEEDED).await?;
            pump(client, socket).await;
        }
        socks::Route::Public(addresses) => {
            let Ok(Ok(mut upstream)) = timeout(
                Duration::from_secs(10),
                TcpStream::connect(addresses.as_slice()),
            )
            .await
            else {
                return socks::reply(&mut client, socks::FAILURE).await;
            };
            socks::reply(&mut client, socks::SUCCEEDED).await?;
            tokio::io::copy_bidirectional(&mut client, &mut upstream).await?;
        }
    }
    Ok(())
}

type Socket = WebSocketStream<MaybeTlsStream<TcpStream>>;

async fn upgrade(access: impl Future<Output = Result<Url, String>>) -> Option<Socket> {
    let url = timeout(Duration::from_secs(15), access).await.ok()?.ok()?;
    let config = WebSocketConfig::default()
        .read_buffer_size(BUFFER_SIZE)
        .write_buffer_size(BUFFER_SIZE)
        .max_frame_size(Some(4 * 1024 * 1024))
        .max_message_size(Some(4 * 1024 * 1024));
    let (socket, _) = timeout(
        Duration::from_secs(10),
        connect_async_with_config(url.as_str(), Some(config), true),
    )
    .await
    .ok()?
    .ok()?;
    Some(socket)
}

async fn pump(mut client: TcpStream, socket: Socket) {
    let (mut reader, mut writer) = client.split();
    let (mut sink, mut stream) = socket.split();
    let upload = async {
        let mut buffer = vec![0; BUFFER_SIZE];
        while let Ok(n @ 1..) = reader.read(&mut buffer).await {
            if sink
                .send(Message::binary(buffer[..n].to_vec()))
                .await
                .is_err()
            {
                break;
            }
        }
    };
    let download = async {
        while let Some(Ok(message)) = stream.next().await {
            match message {
                Message::Binary(data) => {
                    if writer.write_all(&data).await.is_err() {
                        break;
                    }
                }
                Message::Ping(_) | Message::Pong(_) => continue,
                _ => break,
            }
        }
    };
    tokio::select! {
        _ = upload => {}
        _ = download => {}
    }
}

#[cfg(test)]
mod tests;
