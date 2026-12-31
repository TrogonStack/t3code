//! The buttons that open the live previews, and the place of the small browser. The previews
//! themselves are drawn by UIKit, so they are not in these pictures.

use super::*;
use crate::net::thread_calls::{Answer, Method};

fn session(id: &str, url: &str, reveal: bool) -> Value {
    json!({"threadId":"done","tabId":id,"runtime":"server","updatedAt":id,"canGoBack":false,
        "reveal":reveal,"navStatus":{"_tag":"Success","url":url,"title":"Forecast"}})
}

impl Phone {
    fn previewing(&mut self) {
        self.short_thread();
        let mut config = config();
        config["environment"]["capabilities"]["serverBrowser"] = json!(true);
        config["settings"]["enableDeviceSupport"] = json!(true);
        self.apply(
            1,
            Update::Models(
                crate::compose::models(&config),
                Some(Box::new(Info::decode(&config))),
            ),
        );
        self.settle();
    }

    /// What the app has asked the server for so far, by method.
    fn asked_for(&mut self) -> Vec<(Method, async_channel::Sender<Answer>)> {
        let mut asked = Vec::new();
        while let Ok((_, command)) = self.calls.try_recv() {
            if let Command::ThreadCall(request) = command {
                asked.push((request.method, request.reply));
            }
        }
        asked
    }
}

#[test]
fn preview_buttons() {
    capture(&[], |phone| {
        phone.previewing();
        let asked = phone.asked_for();
        let send = |method: Method, value: Value| {
            let (_, reply) = asked.iter().find(|(m, _)| *m == method).expect("call");
            reply.try_send(Ok(value)).expect("answer");
        };
        send(
            Method::PreviewList,
            json!({"serverEpoch":"s","revision":1,
                "sessions":[session("1", "http://localhost:3000/", false)]}),
        );
        phone.settle();
        phone.shot("previews--one-tab");
        send(
            Method::DeviceState,
            json!({"sessions":[
                {"threadId":"done","hostId":"mac","deviceId":"one","platform":"ios"},
                {"threadId":"done","hostId":"mac","deviceId":"two","platform":"android"}]}),
        );
        phone.settle();
        phone.shot("previews--devices-and-tab");
        send(
            Method::PreviewEvents,
            json!({"type":"opened","threadId":"done","tabId":"2","serverEpoch":"s",
                "revision":2,"snapshot":session("2", "http://localhost:3000/", true)}),
        );
        phone.settle();
        phone.shot("previews--floating-browser");
    });
}
