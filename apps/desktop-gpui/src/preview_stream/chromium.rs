use super::*;
use crate::preview_tunnel::PreviewTunnel;
use std::path::Path;

async fn render(
    _binary: &Path,
    _url: &url::Url,
    _port: u16,
    _feed: &Feed,
) -> Result<(), &'static str> {
    Err("Chromium preview unavailable")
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
                    let body = r#"<!doctype html><body style="background:red" onclick="this.style.background='blue'">"#;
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
        let exercise = async {
            rx.wait_for(|v| matches!(v,View::Frame(f) if f.as_bytes(0).unwrap()[2]>225 && f.as_bytes(0).unwrap()[0]<20)).await.unwrap();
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
            rx.wait_for(|v| matches!(v,View::Frame(f) if f.as_bytes(0).unwrap()[0]>225 && f.as_bytes(0).unwrap()[2]<20)).await.unwrap();
        };
        tokio::select! {
            biased;
            _ = local.accept() => panic!("remote page reached the local port"),
            result = render(Path::new(&binary), &url, tunnel.port(), &feed) => panic!("preview ended: {result:?}"),
            _ = serve => unreachable!(),
            result = tokio::time::timeout(Duration::from_secs(18),exercise) => result.unwrap()
        }
        tunnel.close().await;
    }
}
