use super::*;

async fn connect(tunnel: &PreviewTunnel, request: &[u8]) -> (TcpStream, u8) {
    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, tunnel.port()))
        .await
        .unwrap();
    client.write_all(&[5, 1, 0]).await.unwrap();
    let mut method = [0; 2];
    client.read_exact(&mut method).await.unwrap();
    assert_eq!(method, [5, 0]);
    client.write_all(request).await.unwrap();
    let mut reply = [0; 10];
    client.read_exact(&mut reply).await.unwrap();
    assert_eq!(reply[0], 5);
    (client, reply[1])
}

fn decoy() -> std::net::TcpListener {
    let listener = std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
    listener.set_nonblocking(true).unwrap();
    listener
}

fn ensure_untouched(listener: &std::net::TcpListener) {
    assert_eq!(
        listener.accept().unwrap_err().kind(),
        io::ErrorKind::WouldBlock
    );
}

#[tokio::test]
async fn loopback_uses_one_remote_upgrade_and_preserves_pipelined_bytes_until_close() {
    let local = decoy();
    let port = local.local_addr().unwrap().port();
    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = server.local_addr().unwrap();
    let tunnel = PreviewTunnel::bind(move |requested| async move {
        assert_eq!(requested, port);
        Ok(Url::parse(&format!(
            "ws://{address}/api/preview/tunnel?port={requested}"
        ))
        .unwrap())
    })
    .await
    .unwrap();

    let remote = tokio::spawn(async move {
        let (socket, _) = server.accept().await.unwrap();
        let mut ws = tokio_tungstenite::accept_async(socket).await.unwrap();
        let mut received = Vec::new();
        while received.len() < 4 {
            let Message::Binary(chunk) = ws.next().await.unwrap().unwrap() else {
                panic!()
            };
            received.extend_from_slice(&chunk);
        }
        assert_eq!(received, [0, 1, 2, 255]);
        ws.send(Message::binary(vec![5, 4, 3])).await.unwrap();
        assert!(!matches!(ws.next().await, Some(Ok(Message::Binary(_)))));
    });
    let mut request = b"\x05\x01\x00\x03\x09localhost".to_vec();
    request.extend(port.to_be_bytes());
    request.extend([0, 1, 2, 255]);
    let (mut client, status) = connect(&tunnel, &request).await;
    assert_eq!(status, socks::SUCCEEDED);
    let mut result = [0; 3];
    client.read_exact(&mut result).await.unwrap();
    assert_eq!(result, [5, 4, 3]);
    let proxy = client.peer_addr().unwrap();
    tunnel.close().await;
    remote.await.unwrap();
    assert_eq!(client.read(&mut result).await.unwrap(), 0);
    assert!(TcpStream::connect(proxy).await.is_err());
    ensure_untouched(&local);
}

#[tokio::test]
async fn unavailable_access_and_refused_upgrade_never_dial_the_local_port() {
    let local = decoy();
    let mut request = vec![5, 1, 0, 1, 127, 0, 0, 1];
    request.extend(local.local_addr().unwrap().port().to_be_bytes());
    let denied = PreviewTunnel::bind(|_| async { Err("unavailable".into()) })
        .await
        .unwrap();
    assert_eq!(connect(&denied, &request).await.1, socks::FAILURE);
    denied.close().await;

    let server = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await.unwrap();
    let address = server.local_addr().unwrap();
    let disabled = PreviewTunnel::bind(move |port| async move {
        Ok(Url::parse(&format!("ws://{address}/api/preview/tunnel?port={port}")).unwrap())
    })
    .await
    .unwrap();
    let remote = async {
        let (mut socket, _) = server.accept().await.unwrap();
        let mut handshake = [0; 1024];
        assert_ne!(socket.read(&mut handshake).await.unwrap(), 0);
        socket
            .write_all(b"HTTP/1.1 403 Forbidden\r\nx-t3-tunnel-disabled: 1\r\n\r\n")
            .await
            .unwrap();
    };
    let ((_, status), ()) = tokio::join!(connect(&disabled, &request), remote);
    assert_eq!(status, socks::FAILURE);
    disabled.close().await;
    ensure_untouched(&local);
}

#[tokio::test]
async fn forbidden_requests_never_request_access() {
    let tunnel = PreviewTunnel::bind(|_| async { panic!("unexpected tunnel request") })
        .await
        .unwrap();
    for request in [
        [5, 1, 0, 1, 169, 254, 1, 2, 0, 80],
        [5, 1, 0, 1, 127, 0, 0, 1, 0, 0],
        [5, 3, 0, 1, 127, 0, 0, 1, 0, 80],
    ] {
        assert_ne!(connect(&tunnel, &request).await.1, socks::SUCCEEDED);
    }
    tunnel.close().await;
}

#[tokio::test]
async fn dropping_the_preview_cancels_pending_access() {
    let (started, mut pending) = tokio::sync::mpsc::unbounded_channel();
    let tunnel = PreviewTunnel::bind(move |_| {
        let (mut until_closed, wait) = oneshot::channel::<()>();
        started.send(wait).unwrap();
        async move {
            until_closed.closed().await;
            Err("cancelled".into())
        }
    })
    .await
    .unwrap();

    let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, tunnel.port()))
        .await
        .unwrap();
    client
        .write_all(&[5, 1, 0, 5, 1, 0, 1, 127, 0, 0, 1, 0, 80])
        .await
        .unwrap();
    let mut method = [0; 2];
    client.read_exact(&mut method).await.unwrap();
    assert_eq!(method, [5, 0]);

    let cancelled = pending.recv().await.unwrap();
    drop(tunnel);
    assert!(cancelled.await.is_err());
    assert_eq!(client.read(&mut method).await.unwrap(), 0);
}
