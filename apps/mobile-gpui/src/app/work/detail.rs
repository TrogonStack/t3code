use super::*;
use crate::app::message_files::Source;
use crate::net::{activity::Body, media::Asset, transcript::File};
use gpui::Stateful;

const DETAIL_HEIGHT: f32 = 210.;
const CODE: (f32, f32) = (12., 18.);
const INDENT: f32 = 24.5;

impl App {
    /// Everything the agent thought during these steps, in one box that scrolls.
    pub(super) fn thoughts(
        &mut self,
        items: &[Item],
        row: &str,
        max: f32,
        width: f32,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let width = width - INDENT;
        let texts: Vec<_> = items
            .iter()
            .map(|item| self.thought(item, row, width, cx))
            .collect();
        let key = items.first().map(|item| item.id.clone());
        let id = SharedString::from(format!("reasoning-{}", key.unwrap_or_default()));
        let handle = self.work.thoughts.entry(id.clone()).or_default().clone();
        let place = handle.clone();
        let fade = gpui::canvas(
            |_, _, _| {},
            move |bounds, _, window, _| {
                let below = f32::from(place.max_offset().y + place.offset().y);
                let color = gpui::linear_gradient(
                    180.,
                    gpui::linear_color_stop(tint(p.bg, 0.), 0.),
                    gpui::linear_color_stop(tint(p.bg, (below / EDGE).clamp(0., 1.)), 1.),
                );
                window.paint_quad(gpui::fill(bounds, color));
            },
        );
        div()
            .ml(px(INDENT))
            .relative()
            .child(
                div()
                    .id(id)
                    .max_h(px(max))
                    .overflow_y_scroll()
                    .track_scroll(&handle)
                    .child(div().py(px(3.5)).children(texts)),
            )
            .child(fade.absolute().left_0().right_0().bottom_0().h(px(EDGE)))
    }

    fn thought(&mut self, item: &Item, row: &str, width: f32, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let body = &item.activity.body;
        let output = self.work.outputs.get(&item.id).filter(|_| body.omitted);
        let text = match output {
            Some(Output::Ready(full)) => full.body.text.as_str().into(),
            _ => body.text.as_str().into(),
        };
        let status = match output {
            _ if !body.omitted => None,
            Some(Output::Ready(_)) => None,
            Some(Output::Failed(error)) => Some(
                self.local("Couldn't load output: {error}")
                    .replace("{error}", error),
            ),
            Some(Output::Gone) => Some(self.local("Output is no longer available.")),
            Some(Output::Loading) | None => Some(self.local("Loading output…")),
        };
        let entry = Entry {
            id: item.id.clone(),
            kind: Kind::Assistant,
            text,
        };
        let math = self.settings.prefs.appearance.math;
        let blocks = self.markdown.blocks(&entry, math);
        let row = SharedString::from(row.to_owned());
        div()
            .text_color(rgb(p.text))
            .child(transcript::message(&blocks, self, &row, false, width, cx))
            .children(status.map(|status| {
                div()
                    .mt(px(3.5))
                    .font_family(self.settings.prefs.appearance.mono())
                    .text_size(px(CODE.0))
                    .line_height(px(CODE.1))
                    .text_color(rgb(p.muted))
                    .child(status)
            }))
    }

    /// Asks for the rest of the open thoughts, of which the feed holds only the start.
    /// Tries again for those that failed in the `tapped` row.
    pub(in crate::app) fn fetch_thoughts(&mut self, tapped: Option<&str>, cx: &mut Context<Self>) {
        let mut wanted = vec![];
        for shown in &self.work.rows {
            let (items, group) = match &shown.row {
                Row::Details(items) => (items.as_slice(), true),
                Row::Step { item, .. } => (std::slice::from_ref(item), false),
                _ => continue,
            };
            let group = group && items.iter().all(|i| i.activity.kind == Act::Reasoning);
            for item in items {
                let missing = match self.work.outputs.get(&item.id) {
                    None => true,
                    Some(Output::Failed(_)) => tapped == Some(shown.entry.id.as_str()),
                    Some(_) => false,
                };
                if missing
                    && item.activity.kind == Act::Reasoning
                    && item.activity.body.omitted
                    && (group || self.work.open.contains(&item.id))
                {
                    wanted.push((item.id.clone(), shown.entry.id.clone()));
                }
            }
        }
        for (id, row) in wanted {
            self.fetch_output(&id, &row, cx);
        }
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

    fn answer_file(&mut self, file: &File, cx: &Context<Self>) -> Stateful<Div> {
        let ink = self.settings.prefs.appearance.palette().text;
        let picture = file
            .mime
            .starts_with("image/")
            .then(|| self.thumbnail(file, cx))
            .flatten();
        let selector = format!("open-answer-{}", file.id);
        let source = Source::Sent(file.clone());
        div()
            .id(SharedString::from(selector.clone()))
            .debug_selector(move || selector)
            .role(gpui::Role::Link)
            .aria_label(file.name.clone())
            .flex()
            .flex_col()
            .items_start()
            .gap(px(3.5))
            .active(|d| d.opacity(0.7))
            .children(picture.map(|picture| {
                gpui::img(picture)
                    .w(px(160.))
                    .h(px(96.))
                    .object_fit(gpui::ObjectFit::Contain)
            }))
            .child(
                div()
                    .underline()
                    .text_color(rgb(ink))
                    .child(file.name.clone()),
            )
            .on_click(cx.listener(move |app, _, window, cx| {
                app.open_source(&source, &SharedString::default(), window, cx)
            }))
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
                    let files: Vec<_> = answer
                        .files
                        .iter()
                        .map(|file| self.answer_file(file, cx))
                        .collect();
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
                        .children(files)
                }));
        }
        if activity.kind == Act::Reasoning {
            return self.thoughts(std::slice::from_ref(item), row, DETAIL_HEIGHT, width, cx);
        }
        let output = self.work.outputs.get(&item.id);
        let fetched = match output {
            Some(Output::Ready(full)) => Some(full.clone()),
            _ => None,
        };
        let body: &Body = fetched.as_ref().map_or(&activity.body, |full| &full.body);
        let streams = self.streams_output(&activity);
        let notice = match output {
            _ if streams => None,
            Some(Output::Loading) if body.omitted => Some(self.local("Loading output…")),
            Some(Output::Failed(error)) if body.omitted => Some(
                self.local("Couldn't load output: {error}")
                    .replace("{error}", error),
            ),
            Some(Output::Gone) => Some(self.local("Output is no longer available.")),
            _ if body.omitted => Some(self.local("Output is no longer available.")),
            Some(Output::Ready(_))
                if body.output.trim().is_empty()
                    && body.images == 0
                    && activity.image.is_none() =>
            {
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
        let output = (!streams && !shown.is_empty()).then(|| {
            let line = part(if body.output_json { p.text } else { p.muted })
                .when(above, |d| d.mt(px(5.25)));
            if body.output_json {
                line.child(colored("output".into(), "json", shown))
            } else {
                line.child(shown.to_owned())
            }
        });
        let image = activity.image.clone().map(Asset::File);
        let pictures = (0..body.images).map(|index| Asset::Output {
            item: item.id.clone(),
            index,
        });
        let row = SharedString::from(row.to_owned());
        let pictures: Vec<_> = image
            .into_iter()
            .chain(pictures)
            .map(|asset| {
                let key = asset.key();
                let id = SharedString::from(format!("detail-{key}"));
                div()
                    .pb(px(5.25))
                    .child(self.remote_picture(&row, id, &key, "", width, cx))
            })
            .collect();
        let exit = body
            .exit
            .filter(|code| *code != 0)
            .map(|code| part(p.danger).mt(px(5.25)).child(format!("exit {code}")));
        let (exit, last) = if streams { (None, exit) } else { (exit, None) };
        let streamed = streams.then(|| self.stream_view(&item.id)).flatten();
        let call = div()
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
            .children(exit);
        div()
            .pt(px(1.75))
            .pb(px(3.5))
            .children(pictures)
            .child(call)
            .children(streamed)
            .children(last)
    }
}
