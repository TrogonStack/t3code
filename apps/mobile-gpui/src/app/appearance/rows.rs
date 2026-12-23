use super::*;
use crate::{environment_settings::Provider, icons};
use base64::{Engine as _, engine::general_purpose::URL_SAFE_NO_PAD};
use unicode_segmentation::UnicodeSegmentation;

macro_rules! glyph {
    ($fallback:literal) => {
        include_bytes!(concat!(
            "../../../../mobile-nitro/src/ui/icons/",
            $fallback,
            ".svg"
        ))
    };
}

macro_rules! symbol {
    ($fallback:literal) => {
        include_bytes!(concat!("../../../resources/icons/", $fallback, ".svg"))
    };
}

const ITEM_GAP: f32 = 7.;
const LABEL_GAP: f32 = 3.5;

fn project_mark(name: &str) -> String {
    let mut words = name
        .split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty());
    let Some(word) = words.next() else {
        return "PR".into();
    };
    let mut glyphs = word.graphemes(true);
    let first = glyphs.next().unwrap();
    if matches!(first.chars().next().unwrap() as u32,
        0x3040..=0x30ff | 0x3400..=0x9fff | 0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x323af)
    {
        return first.to_owned();
    }
    let second = glyphs
        .find(|glyph| glyph.contains(char::is_numeric))
        .or_else(|| words.next_back()?.graphemes(true).next())
        .or_else(|| word.graphemes(true).next_back())
        .unwrap_or(first);
    [first, second]
        .map(|glyph| {
            glyph
                .to_uppercase()
                .graphemes(true)
                .next()
                .unwrap()
                .to_owned()
        })
        .concat()
}

fn project_color(name: &str, explicit: Option<&str>) -> u32 {
    // ProjectIconColor order and the mobile client's 500-level sRGB swatches.
    const COLORS: [(&str, u32); 18] = [
        ("gray", 0x6a7282),
        ("red", 0xfb2c36),
        ("orange", 0xff6900),
        ("amber", 0xfe9a00),
        ("yellow", 0xf0b100),
        ("lime", 0x7ccf00),
        ("green", 0x00c950),
        ("emerald", 0x00bc7d),
        ("teal", 0x00bba7),
        ("cyan", 0x00b8db),
        ("sky", 0x00a6f4),
        ("blue", 0x2b7fff),
        ("indigo", 0x615fff),
        ("violet", 0x8e51ff),
        ("purple", 0xad46ff),
        ("fuchsia", 0xe12afb),
        ("pink", 0xf6339a),
        ("rose", 0xff2056),
    ];
    if let Some((_, color)) = COLORS.iter().find(|(key, _)| Some(*key) == explicit) {
        return *color;
    }
    let index = name
        .trim()
        .chars()
        .flat_map(char::to_lowercase)
        .fold(0, |n, c| (31 * n + c as usize) % COLORS.len());
    COLORS[index].1
}

fn coordinator(thread: &ThreadRow) -> bool {
    if thread.id.starts_with("coordination-project.") {
        return true;
    }
    let Some((project, generation)) = thread
        .id
        .strip_prefix("project-coordinator.")
        .and_then(|id| id.rsplit_once('.'))
    else {
        return false;
    };
    generation
        .parse::<u64>()
        .is_ok_and(|n| n.to_string() == generation)
        && project == URL_SAFE_NO_PAD.encode(&thread.project_id)
}

fn duration(elapsed_ms: i64) -> String {
    let secs = elapsed_ms.max(0) / 1_000;
    match secs {
        0..60 => format!("{secs}s"),
        60..3600 => format!("{}m", secs / 60),
        _ => format!("{}h {}m", secs / 3600, (secs / 60) % 60),
    }
}

pub(in crate::app) fn wake_time(wake: i64, now: i64) -> String {
    if wake >= 253_402_300_799_000 {
        return "∞".into();
    }
    let minutes = (wake / 60_000 - now / 60_000).max(1);
    match minutes {
        ..60 => format!("{minutes}m"),
        60..1440 => format!("{}h", (minutes + 59) / 60),
        _ => format!("{}d", (minutes + 1439) / 1440),
    }
}

impl App {
    pub(in crate::app) fn thread_row_content(
        &self,
        thread: &ThreadRow,
        env: &Environment,
        now: i64,
        slim: bool,
        cx: &Context<Self>,
    ) -> Div {
        let host = (self.environments.len() > 1).then(|| thread_filters::name(env));
        let row = ThreadCard::new(self, thread, Some(env), host, now);
        let pressure = self.pressure_mark(env, &thread.id, cx);
        if slim {
            row.slim(pressure)
        } else {
            row.card(pressure)
        }
    }

    pub(in crate::app) fn project_tile(
        &self,
        env: &Environment,
        project: &crate::shell_model::Project,
        size: f32,
    ) -> Div {
        let thread = ThreadRow {
            project_id: project.id.clone(),
            project: project.title.clone(),
            ..Default::default()
        };
        let mut card = ThreadCard::new(self, &thread, Some(env), None, 0);
        card.icon_size = size;
        card.project_tile()
    }

    pub(super) fn preview_thread_row(
        &self,
        thread: &ThreadRow,
        host: Option<&str>,
        now: i64,
    ) -> Div {
        ThreadCard::new(self, thread, None, host, now).card(None)
    }
}

struct ThreadCard<'a> {
    app: &'a App,
    thread: &'a ThreadRow,
    env: Option<&'a Environment>,
    host: Option<&'a str>,
    provider: Option<&'a Provider>,
    now: i64,
    state: Option<&'static str>,
    prefs: &'a Preferences,
    colors: Palette,
    title_height: f32,
    icon_size: f32,
    label_size: f32,
    label_height: f32,
}

impl<'a> ThreadCard<'a> {
    fn new(
        app: &'a App,
        thread: &'a ThreadRow,
        env: Option<&'a Environment>,
        host: Option<&'a str>,
        now: i64,
    ) -> Self {
        let prefs = &app.settings.prefs.appearance;
        let scale = prefs.text_size() / 16.;
        let provider = env.and_then(|e| e.info.as_ref()).and_then(|info| {
            info.providers
                .iter()
                .find(|p| p.instance == thread.provider)
        });
        let state = match thread.state {
            None | Some("Done") if thread.shows_woke(now) => Some("Woke"),
            Some("Done") if env.is_some_and(|e| e.status != Status::Connected) => None,
            state => state,
        };
        Self {
            app,
            thread,
            env,
            host,
            provider,
            now,
            state,
            prefs,
            colors: prefs.palette(),
            title_height: (23. * scale).round(),
            icon_size: prefs.text_size() * 1.25,
            label_size: (13. * scale).round().max(8.),
            label_height: (17. * scale).round().max(10.),
        }
    }

    fn label(&self, text: impl Into<SharedString>, color: u32) -> Div {
        div()
            .text_size(px(self.label_size))
            .line_height(px(self.label_height))
            .text_color(rgb(color))
            .whitespace_nowrap()
            .child(text.into())
    }

    fn project_tile(&self) -> Div {
        let size = self.icon_size;
        let tile = row().justify_center().size(px(size));
        let name = &self.thread.project;
        let project = self
            .env
            .and_then(|e| e.projects.iter().find(|p| p.id == self.thread.project_id));
        let icon = project
            .and_then(|p| p.project_icon.as_ref())
            .unwrap_or(&serde_json::Value::Null);
        if let Some(emoji) = icon["emoji"].as_str() {
            return tile
                .text_size(px(size * 0.8))
                .line_height(px(size))
                .child(emoji.to_owned());
        }
        let color = project_color(name, icon["color"].as_str());
        if icon["kind"] == "lucide" && icon["name"] == "message-square-dashed" {
            return icons::symbol("text.bubble", size, false, color, symbol!("message"));
        }
        if icon.is_null()
            && let Some(image) = self
                .env
                .and_then(|env| self.app.project_icon(env, self.thread))
        {
            return tile
                .rounded(px(size * 0.16))
                .overflow_hidden()
                .child(gpui::img(image).size_full());
        }
        if name.trim().is_empty() {
            return icons::symbol(
                "folder.fill",
                size,
                false,
                self.colors.tertiary,
                symbol!("folder"),
            );
        }
        let mark = icon["text"]
            .as_str()
            .map(str::to_owned)
            .unwrap_or_else(|| project_mark(name));
        let ratio = if mark.graphemes(true).count() == 1 {
            0.6
        } else {
            0.515625
        };
        tile.rounded(px(size * 0.25))
            .bg(rgb(color).opacity(0.15))
            .text_color(rgb(color))
            .font_family(self.prefs.mono())
            .font_weight(FontWeight::BOLD)
            .text_size(px(size * ratio))
            .line_height(px(size))
            .child(mark)
    }

    fn provider_icon(&self) -> Div {
        let driver = self.provider.map_or("codex", |p| p.driver.as_str());
        let mut stack = row();
        if let Some(info) = self.env.and_then(|e| e.info.as_ref()) {
            for id in &self.thread.provider_history {
                if id == &self.thread.provider {
                    continue;
                }
                if let Some(prev) = info.providers.iter().find(|p| p.instance == *id) {
                    stack = stack.child(
                        div()
                            .w(px(5.))
                            .mr(px(1.))
                            .h(px(12.))
                            .flex()
                            .flex_none()
                            .overflow_hidden()
                            .opacity(0.3)
                            .child(
                                icons::provider(&prev.driver, self.prefs.is_light()).size(px(12.)),
                            ),
                    );
                }
            }
        }
        let mut mark = div().relative().flex_none().size(px(14.)).child(
            icons::provider(driver, self.prefs.is_light())
                .size(px(14.))
                .opacity(0.6),
        );
        if let Some(badge) = self.provider.and_then(|p| p.badge.as_ref()) {
            let (bg, ink) = badge
                .colors
                .unwrap_or((self.colors.card, self.colors.muted));
            let chip = row()
                .justify_center()
                .min_w(px(12.))
                .h(px(12.))
                .px(px(2.))
                .rounded_full()
                .border_1()
                .border_color(rgb(self.colors.bg))
                .bg(rgb(bg))
                .text_size(px(7.))
                .line_height(px(9.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(rgb(ink))
                .whitespace_nowrap()
                .child(badge.initials.clone());
            mark = mark.child(
                div()
                    .absolute()
                    .bottom(px(-3.))
                    .right(px(-3.))
                    .w(px(32.))
                    .flex()
                    .justify_end()
                    .child(chip),
            );
        }
        stack
            .child(mark)
            .when_some(self.provider_label(), |d, name| {
                d.child(
                    self.label(name.to_owned(), self.colors.tertiary)
                        .ml(px(5.25))
                        .max_w(px(140.))
                        .truncate()
                        .text_ellipsis_middle(),
                )
            })
    }

    fn provider_label(&self) -> Option<&str> {
        self.provider
            .filter(|p| p.driver == "acpRegistry" && p.badge.is_some())
            .map(|p| p.name.as_str())
    }

    fn adaptive(&self, light: u32, dark: u32) -> u32 {
        if self.prefs.is_light() { light } else { dark }
    }

    fn time(&self) -> Div {
        let p = self.colors;
        let Some(state) = self.state else {
            return self
                .label(relative_time(self.thread.updated_ms, self.now), p.tertiary)
                .flex_none();
        };
        let (symbol, fallback, tint): (&str, &'static [u8], u32) = match state {
            "Approval" => (
                "exclamationmark.shield",
                symbol!("shield-question"),
                p.warning,
            ),
            "Input" => (
                "questionmark.bubble",
                symbol!("message-circle-question"),
                self.adaptive(0x4f39f6, 0xa3b3ff),
            ),
            "Request" => (
                "person.crop.circle",
                symbol!("user-circle"),
                self.adaptive(0xc800de, 0xf4a8ff),
            ),
            "Setting up" | "Working" | "Goal" => (
                "circle.dashed",
                symbol!("circle-dashed"),
                self.adaptive(0x0084d1, 0x00bcff),
            ),
            "Waiting" => ("circle.dashed.inset.filled", symbol!("circle-dot"), p.muted),
            "Failed" | "Limited" => (
                "exclamationmark.circle",
                symbol!("alert-circle"),
                if state == "Failed" {
                    p.danger
                } else {
                    p.warning
                },
            ),
            "Woke" => ("alarm", symbol!("alarm"), p.warning),
            "Done" => (
                "checkmark.circle",
                symbol!("circle-check"),
                self.adaptive(0x007a55, 0x5ee9b5),
            ),
            _ => ("wifi.slash", symbol!("wifi-off"), p.muted),
        };
        let started = match state {
            "Setting up" | "Working" | "Goal" => self.thread.working_since_ms,
            "Waiting" => self.thread.completed_ms,
            _ => None,
        };
        let mut label = self.app.local(state);
        if let Some(start) = started {
            label.push(' ');
            label.push_str(&duration(self.now.saturating_sub(start)));
        }
        row()
            .gap(px(LABEL_GAP))
            .child(icons::symbol(symbol, 13., true, tint, fallback))
            .child(self.label(label, tint).font_weight(FontWeight::BOLD))
    }

    fn pr(&self, pr: &PullRequestBadge) -> Div {
        use PullRequestState::*;
        let tint = match pr.state {
            Open => self.adaptive(0x009966, 0x00d492),
            Merged => self.adaptive(0x7f22fe, 0xa684ff),
            Closed => self.adaptive(0xec003f, 0xff637e),
            Unknown | Draft => self.colors.muted,
        };
        let glyph: &'static [u8] = match pr.state {
            _ if pr.stack => symbol!("stack2"),
            Merged => glyph!("tabler-git-merge"),
            Closed => glyph!("tabler-git-pull-request-closed"),
            Draft => glyph!("tabler-git-pull-request-draft"),
            _ => glyph!("tabler-git-pull-request"),
        };
        row()
            .gap(px(LABEL_GAP))
            .child(gpui::svg().data(glyph).size(px(12.)).text_color(rgb(tint)))
            .child(
                self.label(pr.label.clone(), tint)
                    .font_family(self.prefs.mono()),
            )
    }

    fn issues(&self) -> Div {
        let tint = self.colors.tertiary;
        let value = match (self.thread.issues, self.thread.first_issue.as_deref()) {
            (1, Some(key)) => key.strip_prefix('#').unwrap_or(key).to_owned(),
            (1, None) => "1".into(),
            (count, _) => format!("+{count}"),
        };
        row()
            .gap(px(LABEL_GAP))
            .child(
                gpui::svg()
                    .data(glyph!("tabler-circle-dot"))
                    .size(px(12.))
                    .text_color(rgb(tint)),
            )
            .child(self.label(value, tint).font_family(self.prefs.mono()))
    }

    fn busy(&self) -> bool {
        matches!(
            self.state,
            Some("Working" | "Waiting" | "Setting up" | "Goal")
        )
    }

    fn title(&self, slim: bool) -> Div {
        let emphasized =
            self.state.is_some() && self.state != Some("Approval") && !self.busy() && !slim;
        let label = div()
            .min_w_0()
            .flex_1()
            .line_height(px(self.title_height))
            .when(emphasized, |d| d.font_weight(crate::MEDIUM))
            .when(slim, |d| d.text_color(rgb(self.colors.muted)))
            .text_ellipsis()
            .line_clamp(if !slim && self.prefs.layout.wrap {
                2
            } else {
                1
            })
            .child(self.thread.title.clone());
        if !coordinator(self.thread) {
            return label;
        }
        row()
            .flex_1()
            .gap(px(5.25))
            .child(icons::symbol(
                "bubble.left.and.bubble.right",
                self.label_size,
                false,
                self.colors.tertiary,
                symbol!("message"),
            ))
            .child(label)
    }

    fn snippet(&self) -> Option<Div> {
        self.env
            .and_then(|e| e.results.snippet(self.thread))
            .map(|s| self.label(s.to_owned(), self.colors.muted).truncate())
    }

    fn slim(&self, pressure: Option<Div>) -> Div {
        let wake = self.thread.snoozed_until_ms.filter(|&wake| wake > self.now);
        let tint = if wake.is_some() {
            self.adaptive(0x0084d1, 0x00bcff)
        } else {
            self.colors.tertiary
        };
        let time = wake.map_or_else(
            || relative_time(self.thread.settled_ms.or(self.thread.updated_ms), self.now),
            |wake| wake_time(wake, self.now),
        );
        let scale = self.prefs.text_size() / 16.;
        let title = column()
            .flex_1()
            .child(self.title(true).flex_none())
            .when_some(self.provider_label(), |d, label| {
                d.child(
                    self.label(label.to_owned(), self.colors.tertiary)
                        .truncate()
                        .text_ellipsis_middle(),
                )
            })
            .children(self.snippet());
        row()
            .flex_1()
            .gap(px(ITEM_GAP))
            .font_family(self.prefs.font())
            .text_size(px(self.prefs.text_size()))
            .when(!self.thread.project.is_empty(), |d| {
                d.child(self.project_tile().opacity(0.4))
            })
            .child(title)
            .children(pressure)
            .when(
                self.thread.issues > 0
                    && self.prefs.layout.lanes[..3]
                        .iter()
                        .any(|line| line.contains(&Field::Issues)),
                |d| d.child(self.issues()),
            )
            .child(
                row()
                    .gap(px(LABEL_GAP))
                    .when(wake.is_some(), |d| {
                        d.child(icons::symbol("alarm", 12., false, tint, symbol!("alarm")))
                    })
                    .child(
                        self.label(time, tint)
                            .font_family(self.prefs.mono())
                            .text_size(px((14. * scale).round()))
                            .line_height(px((19. * scale).round())),
                    ),
            )
    }

    fn present(&self, field: Field) -> bool {
        match field {
            Field::Environment => self.host.is_some(),
            Field::Provider => self.provider.is_some() || self.env.is_none(),
            Field::Icon | Field::Project => !self.thread.project.is_empty(),
            Field::Branch => self.thread.branch.as_ref().is_some_and(|s| !s.is_empty()),
            Field::PullRequest => self.thread.pull_request.is_some(),
            Field::Issues => self.thread.issues > 0,
            Field::Title | Field::Space | Field::Time => true,
        }
    }

    fn branch_icon(&self) -> Div {
        let branch = |size| {
            icons::symbol(
                "arrow.triangle.branch",
                size,
                false,
                self.colors.tertiary,
                glyph!("tabler-git-branch"),
            )
        };
        if !self.thread.is_worktree {
            return branch(self.label_size);
        }
        let offset = px(-(self.label_size / 6.).round());
        let badge = branch((self.label_size * 9. / 16.).round().max(7.));
        icons::symbol(
            "folder",
            self.label_size,
            false,
            self.colors.tertiary,
            symbol!("folder"),
        )
        .relative()
        .child(badge.absolute().right(offset).bottom(offset))
    }

    fn item(&self, field: Field, title_line: bool) -> Div {
        let p = self.colors;
        let layout = &self.prefs.layout;
        match field {
            Field::Icon => {
                let tile = self.project_tile();
                if title_line {
                    row().h(px(self.title_height)).child(tile)
                } else {
                    tile
                }
            }
            Field::Title => self.title(false),
            Field::Environment => {
                let name = self.host.unwrap_or_default();
                row()
                    .flex_shrink_1()
                    .gap(px(LABEL_GAP))
                    .child(icons::machine(
                        self.env.and_then(|e| e.info.as_deref()),
                        self.label_size,
                        p.tertiary,
                    ))
                    .when(!layout.short_host, |d| {
                        d.child(self.label(name.to_owned(), p.tertiary).truncate())
                    })
            }
            Field::Branch => row()
                .flex_shrink_1()
                .gap(px(LABEL_GAP))
                .child(self.branch_icon())
                .when(!layout.short_branch, |d| {
                    d.child(
                        self.label(self.thread.branch.clone().unwrap_or_default(), p.tertiary)
                            .truncate()
                            .text_ellipsis_middle(),
                    )
                }),
            Field::Project => self
                .label(self.thread.project.clone(), p.tertiary)
                .min_w_0()
                .truncate(),
            Field::PullRequest => self.pr(self.thread.pull_request.as_ref().unwrap()),
            Field::Issues => self.issues(),
            Field::Provider => self.provider_icon(),
            Field::Space => div().flex_1(),
            Field::Time => self.time(),
        }
    }

    fn card(&self, mut pressure: Option<Div>) -> Div {
        use Field::*;
        let layout = &self.prefs.layout;
        let lanes = &layout.lanes[..3];
        let title = lanes
            .iter()
            .position(|lane| lane.contains(&Title))
            .unwrap_or_default();
        let inset = if lanes[title]
            .iter()
            .take_while(|&&f| f != Title)
            .any(|&f| f == Icon && self.present(f))
        {
            self.icon_size + 8.
        } else {
            0.
        };
        let error = self.thread.error.as_deref().filter(|s| !s.is_empty());
        let error_line = error.map(|_| if title == 2 { 1 } else { 2 });
        let slot_time = lanes[0].last() == Some(&Time);
        let trailing =
            slot_time || (self.state.is_some() && !lanes.iter().any(|lane| lane.contains(&Time)));
        // Keep the provider beside the title when its metadata line has folded away.
        let folds = |index: usize| {
            let fields = &lanes[index];
            index != 0
                && index != title
                && Some(index) != error_line
                && !(layout.equal && !fields.is_empty())
                && !fields
                    .iter()
                    .any(|&f| !matches!(f, Provider | Space) && self.present(f))
        };
        let folded_provider = (1..3).any(|i| folds(i) && lanes[i].contains(&Provider));
        let mut body = column()
            .flex_1()
            .gap(px(LABEL_GAP))
            .font_family(self.prefs.font())
            .text_size(px(self.prefs.text_size()))
            .text_color(rgb(self.colors.text));
        for (index, fields) in lanes.iter().enumerate() {
            if folds(index) {
                continue;
            }
            let title_line = index == title;
            let height = if title_line {
                self.title_height
            } else {
                self.label_height
            };
            let mut line = row()
                .gap(px(ITEM_GAP))
                .min_h(px(height))
                .when(title_line, |d| d.items_start())
                .when(index > title, |d| d.pl(px(inset)));
            let shows_error = Some(index) == error_line;
            if let Some(text) = error.filter(|_| shows_error) {
                let tint = if self.state == Some("Limited") {
                    self.colors.warning
                } else {
                    self.colors.danger
                };
                line = line.child(
                    self.label(text.to_owned(), tint)
                        .flex_1()
                        .min_w_0()
                        .truncate(),
                );
            }
            for &field in fields {
                if !self.present(field) || (index == 0 && slot_time && field == Time) {
                    continue;
                }
                if shows_error
                    && (matches!(field, Title | Project | Space)
                        || (field == Environment && !layout.short_host)
                        || (field == Branch && !layout.short_branch))
                {
                    continue;
                }
                let item = self.item(field, title_line).when(field == Title, |d| {
                    d.min_w(px(42.))
                        .when(fields.contains(&Space), |d| d.flex_initial())
                });
                line = line.child(item);
            }
            if title_line && folded_provider && self.present(Provider) {
                line = line.child(self.provider_icon());
            }
            if index == 0 && (trailing || self.thread.pinned || pressure.is_some()) {
                line = line.child(
                    row()
                        .ml_auto()
                        .min_h(px(height))
                        .gap(px(5.25))
                        .when(self.thread.pinned, |d| {
                            d.child(icons::symbol(
                                "pin",
                                11.,
                                false,
                                self.colors.muted,
                                symbol!("pin"),
                            ))
                        })
                        .children(pressure.take())
                        .when(trailing, |d| d.child(self.time())),
                );
            }
            body = body.child(line);
            if title_line && let Some(snippet) = self.snippet() {
                body = body.child(snippet.pl(px(inset)));
            }
        }
        if self.busy() {
            body.opacity(0.55)
        } else if matches!(self.state, None | Some("Woke"))
            && self.env.is_some_and(|e| e.status != Status::Connected)
        {
            body.opacity(0.76)
        } else {
            body
        }
    }
}
