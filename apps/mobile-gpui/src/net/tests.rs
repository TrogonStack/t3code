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

#[tokio::test]
async fn scoped_socket_confirms_writes_and_ignores_old_connection_commands() {
    let (a, b) = tokio::io::duplex(16384);
    let client = WebSocketStream::from_raw_socket(a, Role::Client, None).await;
    let mut peer = WebSocketStream::from_raw_socket(b, Role::Server, None).await;
    let (tx, cmds) = async_channel::unbounded();
    let (updates, rx) = async_channel::unbounded();
    let mut link = Link {
        owner: 4,
        cmds,
        updates,
        selected: None,
    };
    let task = tokio::spawn(async move {
        serve(
            client,
            &mut link,
            Access {
                epoch: 2,
                read: true,
                operate: true,
            },
        )
        .await
    });
    tokio::time::timeout(Duration::from_secs(3),async {
        let shell = request(&mut peer, "orchestration.subscribeShell").await;
        let config = request(&mut peer,"server.getConfig").await;
        let snapshot = json!({"kind":"snapshot","snapshot":{"projects":[{"id":"p","title":"Project"}],
            "threads":[{"id":"t","projectId":"p","title":"Thread"}]}});
        let chunk = json!({"_tag":"Chunk","requestId":shell["id"],"values":[snapshot]});
        peer.send(Message::text(chunk.to_string())).await.unwrap();
        assert!(matches!(rx.recv().await,Ok((4, Update::Threads(..)))));
        reply(&mut peer,&config,json!({"shellOlderSettled":true,"providers":[{
            "instanceId":"example","status":"ready","enabled":true,"models":[{"slug":"model"}]
        }]})).await;
        let (4,Update::Models(models)) = rx.recv().await.unwrap() else {panic!("models")};
        for epoch in [1,2] {
            tx.try_send(Command::Send{epoch,destination:Destination::New{project:"p".into(),model:models[0].clone()},text:format!("message {epoch}")}).unwrap();
        }
        let launch = request(&mut peer,"orchestration.launchThread").await;
        assert_eq!(launch["payload"]["initialMessage"]["text"], "message 2");
        reply(&mut peer,&launch,json!({"threadId":"other"})).await;
        assert!(matches!(rx.recv().await,Ok((4,Update::Sent(Err(_))))));
        tx.try_send(Command::Search{generation:9,query:"find".into(),project:Some("p".into())}).unwrap();
        let search = request(&mut peer,"orchestration.searchThreads").await;
        assert_eq!(search["payload"]["projectIds"], json!(["p"]));
        reply(&mut peer,&search,json!({"matches":[]})).await;
        assert!(matches!(rx.recv().await,Ok((4,Update::Matches(9,Ok(_))))));
        tx.try_send(Command::Open("t".into())).unwrap();
        request(&mut peer,"orchestration.subscribeThread").await;
        tx.try_send(Command::Send{epoch:2,destination:Destination::Thread("t".into()),text:"follow up".into()}).unwrap();
        let dispatch = request(&mut peer,"orchestration.dispatchCommand").await;
        assert_eq!(dispatch["payload"]["threadId"],"t");
        reply(&mut peer,&dispatch,json!({"sequence":3})).await;
        assert!(matches!(rx.recv().await, Ok((4,Update::Sent(Ok(None))))));
        drop(tx);
        assert!(matches!(task.await.unwrap(),Ended::Closed));
    }).await.unwrap();
}
