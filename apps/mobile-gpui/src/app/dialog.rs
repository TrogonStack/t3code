use super::*;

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
        #[cfg(all(target_os = "ios", not(test)))]
        {
            let _ = cx;
            if let Some(host) = glass::native::host(window) {
                let _ = crate::phone::confirm(host, [title, message, "", &ok]);
            }
        }
        #[cfg(any(not(target_os = "ios"), test))]
        {
            let answer = window.prompt(
                gpui::PromptLevel::Warning,
                title,
                Some(message),
                &[ok.as_str()],
                cx,
            );
            cx.spawn(async move |_, _| {
                let _ = answer.await;
            })
            .detach();
        }
    }
}
