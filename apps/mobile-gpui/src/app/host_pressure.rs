//! The mark on a thread that weighs down a machine short of memory or processor time.
use super::*;
use crate::icons;
use crate::net::host_pressure::{Strain, Usage};
use gpui::{Div, Role};

fn readable(bytes: u64) -> String {
    if bytes < 1024 {
        return format!("{bytes} B");
    }
    let mut amount = bytes as f64;
    for unit in ["KB", "MB"] {
        amount /= 1024.;
        let digits = usize::from(amount < 10.);
        let text = format!("{amount:.digits$}");
        if text != "1024" && amount < 1024. {
            return format!("{text} {unit}");
        }
    }
    format!("{:.1} GB", amount / 1024.)
}

impl App {
    fn pressure_note(&self, env: &Environment, thread: &str) -> Option<[String; 2]> {
        let culprit = env
            .pressure
            .iter()
            .find(|culprit| culprit.thread == thread && env.status == Status::Connected)?;
        let usage = match culprit.usage {
            Usage::Bytes(bytes) => readable(bytes),
            Usage::Cores(cores) => self.local_amount("{count} cores", cores),
        };
        let (title, detail) = match culprit.strain {
            Strain::Memory => (
                "Low on memory",
                "Using {usage} while this machine is low on memory. Stopping it helps the rest.",
            ),
            Strain::Processor => (
                "Machine overloaded",
                "Using {usage} while this machine is overloaded. Stopping it helps the rest.",
            ),
        };
        Some([
            self.local(title),
            self.local(detail).replace("{usage}", &usage),
        ])
    }

    pub(super) fn pressure_mark(
        &self,
        env: &Environment,
        thread: &str,
        cx: &Context<Self>,
    ) -> Option<Div> {
        let p = self.settings.prefs.appearance.palette();
        let [title, detail] = self.pressure_note(env, thread)?;
        let key = format!("host-pressure-{}-{thread}", env.id);
        Some(
            div()
                .relative()
                .flex_none()
                .child(icons::feed("exclamationmark.triangle", 11., p.warning))
                .child(
                    div()
                        .id(key.clone())
                        .debug_selector(move || key)
                        .role(Role::Button)
                        .aria_label(detail.clone())
                        .absolute()
                        .inset(px(-8.))
                        .on_click(cx.listener(move |app, _, _, cx| {
                            cx.stop_propagation();
                            app.report(title.clone(), detail.clone(), cx);
                        })),
                ),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn memory_reads_like_the_other_clients() {
        const MB: u64 = 1024 * 1024;
        for (bytes, text) in [
            (512, "512 B"),
            (1_536, "1.5 KB"),
            (640 * MB, "640 MB"),
            (1024 * MB - 1, "1.0 GB"),
            (6 * 1024 * MB + 512 * MB, "6.5 GB"),
        ] {
            assert_eq!(readable(bytes), text);
        }
    }
}
