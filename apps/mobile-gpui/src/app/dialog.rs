use super::*;
use std::future::Future;

impl App {
    /// A message with a single "OK" button.
    pub(super) fn alert(
        &self,
        title: &str,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let title = self.local(title);
        let message = self.local(message);
        self.alert_text(&title, &message, window, cx);
    }

    /// The same for words that are translated or came from the server already.
    pub(super) fn alert_text(
        &self,
        title: &str,
        message: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let ok = self.local("OK");
        let answer = present([title, message, "", &ok], false, window, cx);
        cx.background_spawn(async move {
            answer.await;
        })
        .detach();
    }

    /// Asks before something that cannot be undone. `Cancel` and a dismissed alert both say no.
    pub(super) fn ask(
        &self,
        title: &str,
        message: &str,
        accept: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl Future<Output = bool> + use<> {
        present(
            [title, message, &self.local("Cancel"), accept],
            true,
            window,
            cx,
        )
    }

    /// Asks for one line of text. `Cancel` and a dismissed alert both answer with nothing.
    pub(super) fn ask_for_text(
        &self,
        title: &str,
        message: &str,
        accept: &str,
        window: &Window,
    ) -> impl Future<Output = Option<String>> + use<> {
        let labels = [title, message, &self.local("Cancel"), accept];
        let answer = super::work::ask_text(window, labels, "");
        async move { answer.recv().await.ok() }
    }

    pub(super) fn ask_anywhere(
        &self,
        title: String,
        message: String,
        accept: String,
        cx: &mut Context<Self>,
    ) -> gpui::Task<bool> {
        let cancel = self.local("Cancel");
        cx.spawn(async move |_, cx| {
            let answer = cx.update(|cx| {
                let window = *cx.windows().first()?;
                let labels = [&*title, &message, &cancel, &accept];
                window
                    .update(cx, |_, window, cx| present(labels, false, window, cx))
                    .ok()
            });
            match answer {
                Some(answer) => answer.await,
                None => false,
            }
        })
    }

    pub(super) fn report(&self, title: String, message: String, cx: &mut Context<Self>) {
        let ok = self.local("OK");
        cx.spawn(async move |_, cx| {
            let answer = cx.update(|cx| {
                let window = *cx.windows().first()?;
                window
                    .update(cx, |_, window, cx| {
                        present([&title, &message, "", &ok], false, window, cx)
                    })
                    .ok()
            });
            if let Some(answer) = answer {
                answer.await;
            }
        })
        .detach();
    }
}

#[cfg_attr(all(target_os = "ios", not(test)), allow(unused_variables))]
fn present(
    labels: [&str; 4],
    danger: bool,
    window: &mut Window,
    cx: &mut gpui::App,
) -> impl Future<Output = bool> + use<> {
    #[cfg(all(target_os = "ios", not(test)))]
    {
        let answer =
            glass::native::host(window).map(|host| crate::phone::alert(host, labels, danger));
        async move {
            match answer {
                Some(answer) => answer.recv().await.unwrap_or(false),
                None => false,
            }
        }
    }
    #[cfg(any(not(target_os = "ios"), test))]
    {
        let [title, message, cancel, accept] = labels;
        let level = if danger {
            gpui::PromptLevel::Critical
        } else {
            gpui::PromptLevel::Info
        };
        let answers: Vec<&str> = [cancel, accept]
            .into_iter()
            .filter(|label| !label.is_empty())
            .collect();
        let accepted = answers.len() - 1;
        let message = Some(message).filter(|message| !message.is_empty());
        let answer = window.prompt(level, title, message, &answers, cx);
        async move { answer.await == Ok(accepted) }
    }
}
