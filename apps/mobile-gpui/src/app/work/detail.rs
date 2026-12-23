use super::*;
use crate::net::activity::Body;

const DETAIL_HEIGHT: f32 = 210.;
const CODE: (f32, f32) = (12., 18.);

impl App {
    pub(super) fn reasoning(
        &mut self,
        item: &Item,
        row: &str,
        max: f32,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let entry = Entry {
            id: item.id.clone(),
            kind: Kind::Assistant,
            text: item.activity.body.text.as_str().into(),
        };
        let math = self.settings.prefs.appearance.math;
        let blocks = self.markdown.blocks(&entry, math);
        let row = SharedString::from(row.to_owned());
        let body = transcript::message(&blocks, self, &row, false, width, cx);
        let text = self.settings.prefs.appearance.palette().text;
        div().child(
            div()
                .id(SharedString::from(format!("reasoning-{}", item.id)))
                .max_h(px(max))
                .overflow_y_scroll()
                .text_color(rgb(text))
                .child(body),
        )
    }

    /// Asks the server for the output that it left out of the feed.
    pub(super) fn fetch_output(&mut self, id: &str, row: &str, cx: &mut Context<Self>) {
        if matches!(
            self.work.outputs.get(id),
            Some(Output::Loading | Output::Ready(_))
        ) {
            return;
        }
        let Some((env, thread)) = self.media_scope() else {
            return;
        };
        let (reply, rx) = async_channel::bounded(1);
        let request = Request::Item {
            epoch: env.access.epoch,
            thread: thread.into(),
            item: id.to_owned(),
            reply,
        };
        if self
            .commands
            .try_send((env.id, Command::Media(thread.into(), request)))
            .is_err()
        {
            return;
        }
        let lifetime = Rc::downgrade(&self.media.lifetime);
        let (id, row) = (id.to_owned(), row.to_owned());
        self.work.outputs.insert(id.clone(), Output::Loading);
        cx.spawn(async move |this, cx| {
            let output = match rx.recv().await {
                Ok(Ok(Some(full))) => Some(Output::Ready(Arc::new(*full))),
                Ok(Ok(None)) => Some(Output::Gone),
                Ok(Err(error)) => Some(Output::Failed(error)),
                Err(_) => None,
            };
            let _ = this.update(cx, |app, cx| {
                if lifetime.upgrade().is_none() {
                    return;
                }
                match output {
                    Some(output) => app.work.outputs.insert(id, output),
                    None => app.work.outputs.remove(&id),
                };
                app.remeasure_row(&row);
                cx.notify();
            });
        })
        .detach();
    }

    pub(super) fn detail(&mut self, item: &Item, row: &str, width: f32, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let activity = item.activity.clone();
        if !activity.answers.is_empty() {
            return div()
                .pt(px(1.75))
                .pb(px(3.5))
                .flex()
                .flex_col()
                .gap(px(7.))
                .children(activity.answers.iter().map(|answer| {
                    div()
                        .text_size(px(LABEL.0))
                        .line_height(px(LABEL.1 + 0.33))
                        .flex()
                        .flex_col()
                        .gap(px(3.5))
                        .text_color(rgb(p.muted))
                        .when(!answer.question.is_empty(), |d| {
                            d.child(answer.question.clone())
                        })
                        .when(!answer.text.is_empty(), |d| {
                            d.child(div().ml(px(10.5)).child(answer.text.clone()))
                        })
                        .children(answer.files.iter().map(|name| {
                            div()
                                .underline()
                                .text_color(rgb(p.text))
                                .child(name.clone())
                        }))
                }));
        }
        if activity.kind == Act::Reasoning {
            return div().ml(px(24.5)).py(px(3.5)).child(self.reasoning(
                item,
                row,
                DETAIL_HEIGHT,
                width - 24.5,
                cx,
            ));
        }
        let output = self.work.outputs.get(&item.id);
        let fetched = match output {
            Some(Output::Ready(full)) => Some(full.clone()),
            _ => None,
        };
        let body: &Body = fetched.as_ref().map_or(&activity.body, |full| &full.body);
        let notice = match output {
            Some(Output::Loading) if body.omitted => Some(self.local("Loading output…")),
            Some(Output::Failed(error)) if body.omitted => Some(
                self.local("Couldn't load output: {error}")
                    .replace("{error}", error),
            ),
            Some(Output::Gone) => Some(self.local("Output is no longer available.")),
            _ if body.omitted => Some(self.local("Output is no longer available.")),
            Some(Output::Ready(_)) if body.output.trim().is_empty() => {
                Some(self.local("No output."))
            }
            _ => None,
        };
        let light = self.settings.prefs.appearance.is_light();
        let mono = self.settings.prefs.appearance.mono();
        let input = if !body.command.is_empty() {
            Some((body.command.clone(), "bash"))
        } else if body.args.is_empty() && !body.text.trim().is_empty() {
            let json = body.text.trim_start().starts_with(['{', '[']);
            Some((body.text.clone(), if json { "json" } else { "" }))
        } else {
            None
        };
        let above = input.is_some() || !body.args.is_empty();
        let muted = body.command.is_empty();
        let input = input.map(|(text, language)| {
            if language.is_empty() {
                return gpui::StyledText::new(text);
            }
            self.work
                .code
                .entry(item.id.clone())
                .or_default()
                .highlight(language, text, light, cx)
        });
        let part = |color: u32| {
            div()
                .min_w_0()
                .font_family(mono)
                .text_size(px(CODE.0))
                .line_height(px(CODE.1))
                .text_color(rgb(color))
        };
        let mut colored = |key: String, language: &str, text: &str| {
            self.work
                .code
                .entry(format!("{}/{key}", item.id))
                .or_default()
                .highlight(language, text.to_owned(), light, cx)
        };
        let args: Vec<Div> = body
            .args
            .iter()
            .map(|arg| {
                let name = part(p.muted).child(arg.key.clone());
                if arg.literal {
                    let value = colored(format!("args/{}", arg.key), arg.language, &arg.text);
                    // One monospace column stands for the space between the two.
                    return div()
                        .flex()
                        .gap(px(CODE.0 * 0.6))
                        .child(name)
                        .child(part(p.text).flex_1().child(value));
                }
                if !arg.language.is_empty() {
                    let value = colored(format!("args/{}", arg.key), arg.language, &arg.text);
                    return div()
                        .when(!arg.key.is_empty(), |d| d.child(name))
                        .child(part(p.text).child(value));
                }
                let text = if arg.key.is_empty() {
                    arg.text.clone()
                } else {
                    format!("{} {}", arg.key, arg.text)
                };
                part(p.text).child(gpui::StyledText::new(text).with_highlights([(
                    0..arg.key.len(),
                    gpui::HighlightStyle {
                        color: Some(rgb(p.muted).into()),
                        ..Default::default()
                    },
                )]))
            })
            .collect();
        let shown = body.output.trim_end();
        let output = (!shown.is_empty()).then(|| {
            let line = part(if body.output_json { p.text } else { p.muted })
                .when(above, |d| d.mt(px(5.25)));
            if body.output_json {
                line.child(colored("output".into(), "json", shown))
            } else {
                line.child(shown.to_owned())
            }
        });
        div().pt(px(1.75)).pb(px(3.5)).child(
            div()
                .id(SharedString::from(format!("detail-{}", item.id)))
                .debug_selector({
                    let id = item.id.clone();
                    move || format!("detail-{id}")
                })
                .max_h(px(DETAIL_HEIGHT))
                .overflow_y_scroll()
                .pr(px(7.))
                .children(input.map(|text| part(if muted { p.muted } else { p.text }).child(text)))
                .children(args)
                .children(output)
                .children(notice.map(|text| {
                    div()
                        .text_size(px(12.))
                        .line_height(px(16.))
                        .text_color(rgb(p.muted))
                        .when(above, |d| d.mt(px(5.25)))
                        .child(text)
                }))
                .children(
                    body.exit
                        .filter(|code| *code != 0)
                        .map(|code| part(p.danger).mt(px(5.25)).child(format!("exit {code}"))),
                ),
        )
    }
}
