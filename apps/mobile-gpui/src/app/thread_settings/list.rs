use super::sheet::Page;
use super::*;
use crate::model_catalog::{Entry, Search, favorites, visible};
use gpui::{Div, Stateful};

pub(super) const FAVORITES: &str = "favorites";
/// Providers whose models show before anyone opens them.
const OPEN_DRIVERS: [&str; 3] = ["claudeAgent", "codex", "antigravity"];
const ROW: f32 = 45.;
const ROW_WITH_NOTE: f32 = 52.;
const HEAD: f32 = 47.5;
/// Rows this far outside the screen are only counted, not built.
const AHEAD: f32 = 600.;

#[derive(Debug, PartialEq)]
pub(super) enum Line {
    Head(Head),
    Model(Row),
    Note(String),
    Empty(&'static str),
}

#[derive(Debug, PartialEq)]
pub(super) struct Head {
    key: String,
    label: String,
    /// None for a backend heading inside a provider.
    driver: Option<String>,
    detail: Option<String>,
    count: usize,
    /// None when the section cannot close.
    open: Option<bool>,
}

#[derive(Debug, PartialEq)]
pub(super) struct Row {
    entry: Entry,
    favorites: bool,
    first: bool,
    last: bool,
}

impl Row {
    fn height(&self) -> f32 {
        let body = if self.entry.sub.is_empty() {
            ROW
        } else {
            ROW_WITH_NOTE
        };
        let edges = u8::from(self.first) + u8::from(self.last);
        body + 3.5 * f32::from(edges)
    }
}

struct View<'a> {
    search: Search<'a>,
    provider: Option<&'a str>,
    toggled: &'a HashSet<String>,
    stars: &'a HashSet<(String, String)>,
    applied: Option<&'a Model>,
    /// The checked row: the pick waiting for Save, or the model in use.
    shown: Option<&'a Model>,
}

impl View<'_> {
    fn starred(&self, entry: &Entry) -> bool {
        self.stars
            .contains(&(entry.pick.instance_id.clone(), entry.pick.slug.clone()))
    }

    fn opened(&self, key: &str, by_default: bool) -> bool {
        by_default != self.toggled.contains(key)
    }

    fn runs(&self, entry: &Entry) -> bool {
        self.applied.is_some_and(|model| model.same(&entry.pick))
    }

    fn lines(&self, groups: &[Group], note: impl Fn(&Group) -> Option<String>) -> Vec<Line> {
        let searching = !self.search.query.trim().is_empty();
        let narrowed = self.search.favorites_only || self.provider.is_some() || searching;
        let mut lines = vec![];
        if !narrowed {
            let starred = favorites(groups, |entry| self.starred(entry));
            if !starred.is_empty() {
                let open = self.opened(FAVORITES, true);
                lines.push(Line::Head(Head {
                    key: FAVORITES.into(),
                    label: "Favorites".into(),
                    driver: Some(FAVORITES.into()),
                    detail: None,
                    count: starred.len(),
                    open: Some(open),
                }));
                if open {
                    rows(&mut lines, starred.into_iter().cloned(), true);
                }
            }
        }
        for group in groups {
            if self.provider.is_some_and(|only| only != group.instance) {
                continue;
            }
            let entries = visible(
                group,
                self.search,
                |entry| self.starred(entry),
                |entry| self.shown.is_some_and(|model| model.same(&entry.pick)),
            );
            let note = if self.search.favorites_only {
                None
            } else {
                note(group)
            };
            if entries.is_empty() && note.is_none() {
                continue;
            }
            let runs = group.entries.iter().any(|entry| self.runs(entry));
            let by_default = runs || OPEN_DRIVERS.contains(&group.driver.as_str());
            let open = narrowed || self.opened(&group.instance, by_default);
            lines.push(Line::Head(Head {
                key: group.instance.clone(),
                label: group.label.clone(),
                driver: Some(group.driver.clone()),
                detail: None,
                count: entries.len(),
                open: (!narrowed).then_some(open),
            }));
            if !open {
                continue;
            }
            if group.sub_providers.is_empty() || searching || self.search.favorites_only {
                rows(&mut lines, entries.into_iter().cloned(), false);
            } else {
                self.backends(&mut lines, group, &entries);
            }
            lines.extend(note.map(Line::Note));
        }
        if lines.is_empty() {
            let only_favorites =
                self.search.favorites_only && self.provider.is_none() && !searching;
            lines.push(Line::Empty(if only_favorites {
                "No favorite models"
            } else if narrowed {
                "No matching models"
            } else {
                "No available models"
            }));
        }
        lines
    }

    /// The models of a provider that runs on other providers, under the name of each one.
    fn backends(&self, lines: &mut Vec<Line>, group: &Group, entries: &[&Entry]) {
        let named = |entry: &Entry| group.sub_providers.iter().any(|sub| sub.name == entry.sub);
        let loose = entries.iter().filter(|entry| !named(entry));
        rows(lines, loose.map(|entry| (*entry).clone()), false);
        for sub in &group.sub_providers {
            let models: Vec<_> = entries
                .iter()
                .filter(|entry| entry.sub == sub.name)
                .collect();
            let key = format!("{}:sub-provider:{}", group.instance, sub.name);
            let runs = models.iter().any(|entry| self.runs(entry));
            let open = sub.reason.is_none() && self.opened(&key, runs);
            lines.push(Line::Head(Head {
                key,
                label: sub.name.clone(),
                driver: None,
                detail: sub.reason.clone(),
                count: models.len(),
                open: sub.reason.is_none().then_some(open),
            }));
            if open {
                let models = models.into_iter().map(|entry| Entry {
                    sub: String::new(),
                    ..(*entry).clone()
                });
                rows(lines, models, false);
            }
        }
    }
}

fn rows(lines: &mut Vec<Line>, entries: impl Iterator<Item = Entry>, favorites: bool) {
    let mut entries = entries.peekable();
    let mut first = true;
    while let Some(entry) = entries.next() {
        lines.push(Line::Model(Row {
            entry,
            favorites,
            first,
            last: entries.peek().is_none(),
        }));
        first = false;
    }
}

impl App {
    /// Reads the environment's models again.
    pub(super) fn regroup(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &self.thread_settings.sheet else {
            return;
        };
        let Some(host) = self.settings_host() else {
            return;
        };
        let Some(catalog) = self.catalog(host.owner) else {
            return;
        };
        let groups = catalog.groups(host.place(), host.model.as_ref(), sheet.manage_hidden);
        let flags = &self.thread_settings.stars;
        let stars = groups
            .iter()
            .flat_map(|group| &group.entries)
            .filter(|entry| match flags.get(&key(host.owner, &entry.pick)) {
                Some(flag) => flag.on,
                None => catalog.is_favorite(&entry.pick),
            })
            .map(|entry| (entry.pick.instance_id.clone(), entry.pick.slug.clone()))
            .collect();
        if let Some(sheet) = &mut self.thread_settings.sheet {
            sheet.groups = Rc::new(groups);
            sheet.stars = stars;
        }
        self.relist(cx);
    }

    /// Shows the list anew from its top, for a search or a filter that leaves less of it.
    pub(super) fn narrow(&mut self, cx: &mut Context<Self>) {
        if let Some(sheet) = &self.thread_settings.sheet {
            sheet.scroll.set_offset(gpui::Point::default());
        }
        self.relist(cx);
    }

    pub(super) fn relist(&mut self, cx: &mut Context<Self>) {
        let Some(sheet) = &self.thread_settings.sheet else {
            return;
        };
        let Some(host) = self.settings_host() else {
            return;
        };
        let query = sheet.search.read(cx).text().to_owned();
        let view = View {
            search: Search {
                query: &query,
                favorites_only: sheet.favorites_only,
                legacy: sheet.legacy || sheet.manage_hidden,
            },
            provider: sheet.provider.as_deref(),
            toggled: &sheet.toggled,
            stars: &sheet.stars,
            applied: host.model.as_ref(),
            shown: sheet.pending.as_ref().or(host.model.as_ref()),
        };
        let lines = view.lines(&sheet.groups, |group| {
            let notice = group.updates.notice(&query)?;
            let names = feed::join_names(notice.names.clone(), &|text| self.local(text));
            Some(notice.fill(&self.local(notice.text), &names))
        });
        if let Some(sheet) = &mut self.thread_settings.sheet {
            sheet.lines = Rc::new(lines);
        }
        cx.notify();
    }

    fn toggle_section(&mut self, key: &str, cx: &mut Context<Self>) {
        if let Some(sheet) = &mut self.thread_settings.sheet
            && !sheet.toggled.remove(key)
        {
            sheet.toggled.insert(key.to_owned());
        }
        self.relist(cx);
    }

    fn press_model(&mut self, pick: &Model, cx: &mut Context<Self>) {
        let Some(host) = self.settings_host() else {
            return;
        };
        crate::phone::selection_tick();
        let applied = host.model.as_ref().is_some_and(|model| model.same(pick));
        let options = self.remembered_options(pick);
        let Some(sheet) = &mut self.thread_settings.sheet else {
            return;
        };
        let again = sheet.pending.as_ref().is_some_and(|model| model.same(pick));
        if applied {
            sheet.pending = None;
            sheet.prompt = None;
        } else if !again {
            sheet.pending = Some(Model {
                options,
                ..pick.clone()
            });
            sheet.prompt = None;
            self.ask_limits(&host, &pick.instance_id, cx);
        }
        self.relist(cx);
    }

    pub(super) fn models_page(&self, host: &Host, window: &Window, cx: &mut Context<Self>) -> Div {
        let Some(sheet) = &self.thread_settings.sheet else {
            return div();
        };
        let shown = sheet.pending.as_ref().or(host.model.as_ref());
        let can_save = self.can_save_models(host.owner);
        let top = -f32::from(sheet.scroll.offset().y) - AHEAD;
        let bottom = top + f32::from(window.viewport_size().height) + 2. * AHEAD;
        let mut page = div().flex().flex_col().pt(px(4.));
        let (mut at, mut skipped) = (4., 0.);
        for (index, line) in sheet.lines.iter().enumerate() {
            let height = match line {
                Line::Head(_) => HEAD,
                Line::Model(row) => row.height(),
                Line::Note(_) | Line::Empty(_) => ROW,
            };
            let near = at + height > top && at < bottom;
            at += height;
            if let Line::Model(row) = line {
                if !near {
                    skipped += height;
                    continue;
                }
                page = page.children(spacer(&mut skipped));
                let checked = shown.is_some_and(|model| model.same(&row.entry.pick));
                page = page.child(self.model_line(host, index, row, checked, can_save, cx));
                continue;
            }
            page = page.children(spacer(&mut skipped));
            page = match line {
                Line::Head(head) => page.child(self.section_line(head, cx)),
                Line::Note(text) => page.child(self.note_line(text)),
                Line::Empty(text) => page.child(self.empty_line(text)),
                Line::Model(_) => page,
            };
        }
        page.children(spacer(&mut skipped))
            .child(self.options_block(host, cx))
            .pb(px(self.settings_bottom(window)))
    }

    fn section_line(&self, head: &Head, cx: &Context<Self>) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let label = if head.key == FAVORITES {
            self.local("Favorites")
        } else {
            head.label.clone()
        };
        let icon = head.driver.as_deref().map(|driver| {
            if driver == FAVORITES {
                icons::feed("star.fill", 15., p.text)
            } else {
                icons::provider_sized(driver, p.light, 15.)
            }
        });
        let title = div()
            .min_w_0()
            .text_size(px(14.))
            .line_height(px(19.))
            .font_weight(crate::MEDIUM)
            .text_color(rgb(p.muted))
            .child(label.clone());
        let row = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.))
            .mx(px(14.))
            .px(px(3.5))
            .children(icon);
        let Some(open) = head.open else {
            let row = row
                .min_h(px(31.5))
                .pt(px(3.5))
                .when(head.driver.is_none(), |d| d.mt(px(3.5)));
            return match &head.detail {
                Some(detail) => row.child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .py(px(3.5))
                        .child(title)
                        .child(small(p.muted).child(detail.clone())),
                ),
                None => row.child(title),
            };
        };
        let key = head.key.clone();
        let count = i64::try_from(head.count).unwrap_or(i64::MAX);
        let spoken = self
            .local_count("{provider}, {count} models", count)
            .replace("{provider}", &label);
        let id = format!("settings-section-{key}");
        div().child(
            row.id(id.clone())
                .debug_selector(move || id)
                .role(gpui::Role::Button)
                .aria_label(spoken)
                .aria_expanded(open)
                .mt(px(3.5))
                .pt(px(7.))
                .min_h(px(44.))
                .active(|d| d.opacity(0.6))
                .child(title)
                .child(div().flex_1())
                .when(!open, |d| {
                    d.child(
                        div()
                            .text_size(px(12.))
                            .line_height(px(16.))
                            .font_weight(crate::MEDIUM)
                            .text_color(rgb(p.muted))
                            .child(head.count.to_string()),
                    )
                })
                .child(Chevron::Expand { expanded: open }.render(subtle_icon(p)))
                .on_click(cx.listener(move |app, _, _, cx| app.toggle_section(&key, cx))),
        )
    }

    fn note_line(&self, text: &str) -> Div {
        let p = self.settings.prefs.appearance.palette();
        small(p.muted).mx(px(28.)).mt(px(7.)).child(text.to_owned())
    }

    fn empty_line(&self, text: &str) -> Div {
        let p = self.settings.prefs.appearance.palette();
        div()
            .px(px(28.))
            .py(px(49.))
            .text_center()
            .text_size(px(14.))
            .line_height(px(19.))
            .text_color(rgb(p.muted))
            .child(self.local(text))
    }

    fn model_line(
        &self,
        host: &Host,
        index: usize,
        row: &Row,
        checked: bool,
        can_save: bool,
        cx: &Context<Self>,
    ) -> Div {
        let p = self.settings.prefs.appearance.palette();
        let Row {
            entry,
            favorites,
            first,
            last,
        } = row;
        let pick = entry.pick.clone();
        let slug = &pick.slug;
        let dead = entry.unavailable || entry.hidden;
        let id = if *favorites {
            format!("settings-favorite-{slug}")
        } else {
            format!("settings-model-{slug}")
        };
        let tag = |text: &str, fill: Option<u32>| {
            let text = self.local(text);
            match fill {
                Some(fill) => div()
                    .flex_none()
                    .rounded(px(6.))
                    .bg(rgb(fill))
                    .px(px(5.25))
                    .py(px(1.75))
                    .text_size(px(11.))
                    .line_height(px(14.))
                    .font_weight(crate::HEAVY)
                    .text_color(rgb(p.muted))
                    .child(text),
                None => small(p.muted).flex_none().child(text),
            }
        };
        let name = div()
            .flex()
            .flex_row()
            .items_center()
            .gap(px(7.))
            .child(
                div()
                    .min_w_0()
                    .truncate()
                    .text_size(px(16.))
                    .line_height(px(23.))
                    .font_weight(crate::MEDIUM)
                    .child(entry.name.clone()),
            )
            .when(entry.default, |d| {
                d.child(tag("Default", Some(p.subtle_strong)))
            })
            .when(entry.legacy, |d| d.child(tag("Legacy", Some(p.subtle))))
            .when(entry.hidden, |d| d.child(tag("Hidden", None)))
            .when(entry.unavailable, |d| {
                d.child(tag("Unavailable", None).text_color(rgb(p.text)))
            });
        let chosen = pick.clone();
        let press = div()
            .id((gpui::ElementId::from("settings-pick"), index.to_string()))
            .debug_selector(move || id)
            .role(gpui::Role::RadioButton)
            .aria_label(entry.name.clone())
            .aria_selected(checked)
            .flex_1()
            .min_w_0()
            .min_h(px(44.))
            .flex()
            .flex_row()
            .items_center()
            .gap(px(8.75))
            .when(*favorites, |d| {
                d.child(
                    div()
                        .w(px(17.5))
                        .flex_none()
                        .flex()
                        .justify_center()
                        .child(icons::provider_sized(&entry.driver, p.light, 16.)),
                )
            })
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .py(px(5.25))
                    .child(name)
                    .when(!entry.sub.is_empty(), |d| {
                        d.child(small(p.muted).truncate().child(entry.sub.clone()))
                    }),
            )
            .when(checked, |d| d.child(icons::check(16., p.text)))
            .when(!dead, |d| {
                d.active(|d| d.opacity(0.7))
                    .on_click(cx.listener(move |app, _, _, cx| app.press_model(&chosen, cx)))
            });
        let manage = self
            .thread_settings
            .sheet
            .as_ref()
            .is_some_and(|sheet| sheet.manage_hidden);
        div()
            .mx(px(14.))
            .pl(px(14.))
            .pr(px(3.5))
            .flex()
            .flex_row()
            .items_center()
            .bg(rgb(p.panel))
            .when(*first, |d| d.rounded_t(px(14.)).pt(px(3.5)))
            .when(*last, |d| d.rounded_b(px(14.)).pb(px(3.5)))
            .when(!last, |d| {
                d.border_b_1().border_color(appearance::tint(p.line, 0.7))
            })
            .child(press)
            .when(manage && entry.can_hide && can_save, |d| {
                d.child(self.hide_button(host, index, entry, cx))
            })
            .when(can_save, |d| d.child(self.star_button(index, entry, cx)))
    }

    fn hide_button(
        &self,
        host: &Host,
        index: usize,
        entry: &Entry,
        cx: &Context<Self>,
    ) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let hidden = entry.hidden;
        let busy = self
            .thread_settings
            .hides
            .contains_key(&key(host.owner, &entry.pick));
        let label = if hidden {
            "Show model: {provider}, {model}"
        } else {
            "Hide model: {provider}, {model}"
        };
        let icon = if hidden {
            icons::feed("eye.slash", 18., subtle_icon(p))
        } else {
            icons::feed("eye", 18., p.text)
        };
        let pick = entry.pick.clone();
        side_button(("settings-hide", index), self.about(label, entry))
            .debug_selector({
                let slug = pick.slug.clone();
                move || format!("settings-hide-{slug}")
            })
            .child(icon)
            .when(busy, |d| d.opacity(0.4))
            .when(!busy, |d| {
                d.on_click(cx.listener(move |app, _, _, cx| {
                    app.toggle_hidden(&pick, !hidden, cx);
                }))
            })
    }

    fn star_button(&self, index: usize, entry: &Entry, cx: &Context<Self>) -> Stateful<Div> {
        let p = self.settings.prefs.appearance.palette();
        let pick = entry.pick.clone();
        let on = self.thread_settings.sheet.as_ref().is_some_and(|sheet| {
            sheet
                .stars
                .contains(&(pick.instance_id.clone(), pick.slug.clone()))
        });
        let (label, icon) = if on {
            (
                "Remove from favorites: {provider}, {model}",
                icons::feed("star.fill", 18., p.text),
            )
        } else {
            (
                "Add to favorites: {provider}, {model}",
                icons::feed("star", 18., subtle_icon(p)),
            )
        };
        side_button(("settings-star", index), self.about(label, entry))
            .debug_selector({
                let slug = pick.slug.clone();
                move || format!("settings-star-{slug}")
            })
            .child(icon)
            .on_click(cx.listener(move |app, _, _, cx| app.toggle_favorite(&pick, cx)))
    }

    fn about(&self, label: &str, entry: &Entry) -> String {
        self.local(label)
            .replace("{provider}", &entry.provider)
            .replace("{model}", &entry.name)
    }

    pub(super) fn set_manage_hidden(&mut self, on: bool, cx: &mut Context<Self>) {
        if let Some(sheet) = &mut self.thread_settings.sheet {
            sheet.manage_hidden = on;
            sheet.page = Page::Models;
        }
        self.regroup(cx);
    }
}

fn spacer(skipped: &mut f32) -> Option<Div> {
    let height = std::mem::take(skipped);
    (height > 0.).then(|| div().flex_none().h(px(height)))
}

fn side_button(id: (&'static str, usize), label: String) -> Stateful<Div> {
    div()
        .id(id)
        .role(gpui::Role::Button)
        .aria_label(label)
        .size(px(44.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .active(|d| d.opacity(0.6))
}

pub(super) fn small(color: u32) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(17.))
        .text_color(rgb(color))
}

pub(super) fn subtle_icon(p: appearance::Palette) -> u32 {
    if p.light { 0x71717b } else { 0x818181 }
}
