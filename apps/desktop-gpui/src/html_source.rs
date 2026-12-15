#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Source {
    pub text: String,
    pub truncated: bool,
}

#[derive(Clone, Debug)]
pub struct Reply(async_channel::Sender<Option<Source>>);

impl PartialEq for Reply {
    fn eq(&self, other: &Self) -> bool {
        self.0.same_channel(&other.0)
    }
}

impl Eq for Reply {}

impl Reply {
    pub fn channel() -> (Self, async_channel::Receiver<Option<Source>>) {
        let (sender, receiver) = async_channel::bounded(1);
        (Self(sender), receiver)
    }

    pub fn is_closed(&self) -> bool {
        self.0.is_closed()
    }

    pub async fn closed(&self) {
        self.0.closed().await;
    }

    pub fn finish(self, source: Option<Source>) {
        let _ = self.0.try_send(source);
    }
}
