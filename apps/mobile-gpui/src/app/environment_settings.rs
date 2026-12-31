use super::settings::{MUTED, PANEL, TEXT};
use super::*;
use crate::environment_settings::Provider;
use crate::icons::{self, Chevron, Icon};
use gpui::Div;

const GREEN: u32 = 0x2ac497;

#[derive(Default)]
pub(super) struct State {
    routing: Option<Owner>,
    permissions: Option<Owner>,
    provider: Option<(Owner, String)>,
    refresh: Option<(Owner, &'static str)>,
}

impl State {
    pub(super) fn refreshed(&mut self, owner: Owner, success: bool) {
        if let Some((_, message)) = self.refresh.as_mut().filter(|(id, _)| *id == owner) {
            *message = if success {
                "Updated"
            } else {
                "Could not refresh"
            };
        }
    }

    pub(super) fn reset(&mut self, owner: Owner) {
        self.refresh.take_if(|(id, _)| *id == owner);
        self.provider.take_if(|(id, _)| *id == owner);
        self.permissions.take_if(|id| *id == owner);
        self.routing.take_if(|id| *id == owner);
    }
}

fn column() -> Div {
    div().flex().flex_col().min_w_0()
}

fn panel() -> Div {
    column()
        .flex_none()
        .gap(px(21.))
        .text_color(rgb(TEXT))
        .text_size(px(16.))
}

fn card() -> Div {
    column().rounded(px(22.)).bg(rgb(PANEL))
}

fn row() -> Div {
    div()
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(14.))
        .py(px(11.))
        .min_h(px(48.))
}

fn action(id: String) -> gpui::Stateful<Div> {
    row()
        .id(id.clone())
        .debug_selector(move || id)
        .role(gpui::Role::Button)
}

fn secondary(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(px(13.))
        .line_height(px(18.))
        .text_color(rgb(MUTED))
        .child(text.into())
}

fn section(title: impl Into<SharedString>, body: Div) -> Div {
    column()
        .gap(px(7.))
        .child(secondary(title).px(px(7.)).text_size(px(14.)))
        .child(body)
}

fn label_for(env: &Environment) -> String {
    env.info
        .as_ref()
        .and_then(|i| i.name.clone())
        .unwrap_or_else(|| {
            env.base
                .split_once("://")
                .map_or(env.base.as_str(), |(_, host)| host)
                .to_owned()
        })
}

fn version_line(provider: &Provider) -> String {
    let current = provider.version.as_deref().unwrap_or("Version unknown");
    match &provider.latest {
        Some(latest) if latest != current => format!("{current} · Latest {latest}"),
        _ => current.to_owned(),
    }
}

impl App {
    fn connection_row(&self, env: &Environment, detail: bool, cx: &mut Context<Self>) -> Div {
        let owner = env.id;
        let (status, dot) = match env.status {
            Status::Connected => ("Connected", GREEN),
            Status::Connecting => ("Connecting…", 0xffbe4d),
            Status::Idle | Status::Failed(_) => ("Offline", MUTED),
        };
        let identity = column()
            .flex_1()
            .gap(px(2.))
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(5.25))
                    .child(div().flex_none().size(px(8.)).rounded_full().bg(rgb(dot)))
                    .child(icons::machine(env.info.as_deref(), 14., MUTED))
                    .child(
                        div()
                            .flex_1()
                            .truncate()
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(label_for(env)),
                    ),
            )
            .child(secondary(env.base.clone()).truncate())
            .child(secondary(status));
        let open =
            move |this: &mut Self, _: &ClickEvent, _: &mut Window, cx: &mut Context<Self>| {
                this.settings_page(settings::Page::Environment(owner), cx);
            };
        div()
            .flex()
            .items_center()
            .px(px(14.))
            .gap(px(10.5))
            .map(|d| {
                if detail {
                    d.child(identity.py(px(12.)))
                } else {
                    d.child(
                        identity
                            .py(px(12.))
                            .id(format!("environment-{owner}"))
                            .debug_selector(move || format!("environment-{owner}"))
                            .role(gpui::Role::Button)
                            .aria_label(label_for(env))
                            .on_click(cx.listener(open)),
                    )
                }
            })
            .child(
                div()
                    .id(format!("disconnect-{owner}"))
                    .debug_selector(move || format!("disconnect-{owner}"))
                    .role(gpui::Role::Switch)
                    .aria_toggled(true.into())
                    .aria_label(
                        self.local("Enable {environment}")
                            .replace("{environment}", &label_for(env)),
                    )
                    .h(px(48.))
                    .flex_none()
                    .flex()
                    .items_center()
                    .child(controls::switch_track(true, 0x346bf1))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.disconnect(owner, window, cx);
                        if !this.environments.is_empty() && detail {
                            this.settings_page(settings::Page::Environments, cx);
                        }
                    })),
            )
            .when(!detail, |d| {
                d.child(
                    div()
                        .id(format!("environment-detail-{owner}"))
                        .debug_selector(move || format!("environment-detail-{owner}"))
                        .flex_none()
                        .size(px(44.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(Chevron::Connection.render(controls::ICON_MUTED))
                        .on_click(cx.listener(open)),
                )
            })
    }

    pub(super) fn environment_panel(&self, cx: &mut Context<Self>) -> Div {
        let mut result = panel();
        if !self.environments.is_empty() {
            result = result.child(
                card().children(
                    self.environments
                        .iter()
                        .map(|env| self.connection_row(env, false, cx)),
                ),
            );
        }
        let saved = self.saved_servers(cx);
        if !saved.is_empty() {
            result = result.child(section("Disconnected", column().gap_2().children(saved)));
        }
        if self.environments.is_empty() {
            return result.child(
                card().child(
                    action("add-first-environment".to_owned())
                        .child("Add environment")
                        .on_click(
                            cx.listener(|this, _, window, cx| this.add_environment(window, cx)),
                        ),
                ),
            );
        }
        let routing = card().children(self.environments.iter().map(|env| {
            let owner = env.id;
            let expanded = self.environment_settings.routing == Some(owner);
            column()
                .child(
                    controls::expandable_row(
                        format!("pr-routing-{owner}"),
                        self.local("{environment} pull request routing")
                            .replace("{environment}", &label_for(env)),
                        column()
                            .gap(px(2.))
                            .child(div().font_weight(FontWeight::BOLD).child(label_for(env)))
                            .child(secondary(env.base.clone()).truncate()),
                        secondary(self.local("Off")).text_size(px(14.)),
                        expanded,
                    )
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.environment_settings.routing = (!expanded).then_some(owner);
                            cx.notify();
                        })),
                )
                .when(expanded, |d| {
                    d.children(
                        [
                            ("Off", "Keep source control requests on this environment."),
                            (
                                "Read PRs",
                                "Share PR data with other enabled environments.",
                            ),
                            (
                                "Read and act",
                                "Actions may use broader source control permissions than the original environment.",
                            ),
                        ]
                        .into_iter()
                        .enumerate()
                        .map(|(i, (name, description))| {
                            row()
                                .child(
                                    column()
                                        .flex_1()
                                        .gap_1()
                                        .child(
                                            div()
                                                .when(i != 0, |d| d.text_color(rgb(MUTED)))
                                                .child(self.local(name)),
                                        )
                                        .child(secondary(self.local(description))),
                                )
                                .when(i == 0, |d| {
                                    d.child(Icon::Check.render().text_color(rgb(0x4596ff)))
                                })
                        }),
                    )
                })
        }));
        result.child(section(self.local("Pull request routing"), routing)).child(
            secondary("This client keeps pull requests on their original server. Cross-environment routing is unavailable.").px(px(7.)).text_size(px(14.))
        )
    }

    fn refresh_row(&self, env: &Environment, cx: &mut Context<Self>) -> Div {
        let owner = env.id;
        let notice = self
            .environment_settings
            .refresh
            .filter(|(id, _)| *id == owner);
        let read = env.status == Status::Connected && env.access.read;
        if !read {
            return row().child(secondary(if env.status == Status::Connected {
                "This connection cannot read server data."
            } else {
                "Waiting for this server to reconnect."
            }));
        }
        div().child(
            action(format!("refresh-environment-{owner}"))
                .child(icons::refresh(18., TEXT))
                .child(div().flex_1().child("Refresh server data"))
                .when_some(notice, |d, (_, text)| d.child(secondary(text)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    let Some(e) = this
                        .environments
                        .iter()
                        .find(|e| e.id == owner && e.status == Status::Connected && e.access.read)
                    else {
                        return;
                    };
                    let sent = this
                        .commands
                        .try_send((
                            owner,
                            Command::RefreshEnvironment {
                                epoch: e.access.epoch,
                            },
                        ))
                        .is_ok();
                    this.environment_settings.refresh = Some((
                        owner,
                        if sent {
                            "Refreshing…"
                        } else {
                            "Could not refresh"
                        },
                    ));
                    cx.notify();
                })),
        )
    }

    pub(super) fn environment_detail(&self, owner: Owner, cx: &mut Context<Self>) -> Div {
        let Some(env) = self.environments.iter().find(|e| e.id == owner) else {
            return panel().child(secondary("Environment disconnected."));
        };
        let info = env
            .info
            .as_deref()
            .filter(|_| env.access.read && env.status == Status::Connected);
        let routes = info.map_or(&[][..], |i| i.routes.as_slice());
        let current = routes.iter().find(|r| r.address == env.base);
        let show_permissions = self.environment_settings.permissions == Some(owner);
        let route = |name: &'static str, address: &str, active: bool, discovered: bool| {
            row().child(
                column()
                    .flex_1()
                    .gap_1()
                    .child(
                        div()
                            .flex()
                            .items_center()
                            .gap_2()
                            .child(name)
                            .when(active, |d| {
                                d.child(
                                    div()
                                        .rounded_full()
                                        .px_2()
                                        .py_0p5()
                                        .bg(rgb(0x123a2e))
                                        .text_color(rgb(GREEN))
                                        .text_size(px(11.))
                                        .child("In use"),
                                )
                            }),
                    )
                    .child(secondary(if discovered {
                        format!("{address} · Found automatically")
                    } else {
                        address.to_owned()
                    })),
            )
        };
        let route_card = card()
            .child(
                action(format!("permissions-{owner}"))
                    .aria_expanded(show_permissions)
                    .child(Icon::Check.render().size(px(18.)))
                    .child("Your permissions")
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.environment_settings.permissions =
                            (!show_permissions).then_some(owner);
                        cx.notify();
                    })),
            )
            .when(show_permissions, |d| {
                if env.status != Status::Connected {
                    return d
                        .child(row().child(secondary("Permissions unavailable while offline.")));
                }
                d.children(
                    [
                        ("Read threads", env.access.read),
                        ("Send messages", env.access.read && env.access.operate),
                        ("Read diagnostics", env.access.diagnostics),
                        ("Change settings", env.access.settings_write),
                    ]
                    .into_iter()
                    .map(|(name, allowed)| {
                        row()
                            .justify_between()
                            .child(secondary(name))
                            .child(secondary(if allowed { "Allowed" } else { "Unavailable" }))
                    }),
                )
            })
            .child(route(
                current.map_or("Server", |r| r.name),
                &env.base,
                env.status == Status::Connected,
                current.is_some(),
            ))
            .children(
                routes
                    .iter()
                    .filter(|r| r.address != env.base)
                    .map(|r| route(r.name, &r.address, false, true)),
            );
        let versions = card()
            .child(self.refresh_row(env, cx))
            .when_some(info, |d, info| {
                d.children(info.providers.iter().map(|p| {
                    row().child(
                        column()
                            .flex_1()
                            .gap_1()
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap_2()
                                    .child(crate::icons::provider(&p.driver, false))
                                    .child(
                                        div()
                                            .flex_1()
                                            .truncate()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(p.name.clone()),
                                    ),
                            )
                            .child(secondary(version_line(p)))
                            .when(p.update_available, |d| {
                                d.child(secondary(
                                    "Update this provider on the environment’s machine.",
                                ))
                            }),
                    )
                }))
            });
        panel()
            .child(section(
                "Connection",
                card().child(self.connection_row(env, true, cx)),
            ))
            .child(section("Routes", route_card))
            .child(section(
                "T3 Code",
                card().child(
                    row().child(
                        info.and_then(|i| i.version.as_ref())
                            .map(|v| format!("Version {v}"))
                            .unwrap_or_else(|| "Version unavailable".to_owned()),
                    ),
                ),
            ))
            .child(section("Providers", versions))
    }

    pub(super) fn providers_panel(&self, cx: &mut Context<Self>) -> Div {
        let selected = self.settings.owner.or(self.filter);
        let mut body = panel();
        let mut found = false;
        for env in self
            .environments
            .iter()
            .filter(|e| selected.is_none_or(|id| id == e.id))
        {
            found = true;
            let owner = env.id;
            let info = env
                .info
                .as_deref()
                .filter(|_| env.status == Status::Connected && env.access.read);
            let accounts = card().when_some(info, |d, info| {
                d.when(info.providers.is_empty(), |d| d.child(row().child(secondary("No providers reported."))))
                    .children(info.providers.iter().map(|p| {
                        let key = (owner, p.instance.clone());
                        let expanded = self.environment_settings.provider.as_ref() == Some(&key);
                        let needs_setup = p.status == "Not signed in";
                        column().child(action(format!("provider-{owner}-{}", p.instance))
                            .aria_expanded(expanded)
                            .child(column().flex_1().gap(px(2.))
                                .child(div().truncate().child(p.name.clone()))
                                .child(secondary(p.status)))
                            .child(div().rounded_full().min_w(px(42.)).h(px(42.)).px_3().flex().justify_center().items_center()
                                .bg(rgb(if needs_setup { ACCENT } else { 0x101011 }))
                                .text_size(px(14.)).font_weight(FontWeight::SEMIBOLD)
                                .map(|d| if needs_setup { d.child("Sign-in help") } else { d.child(icons::more(TEXT)) }))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.environment_settings.provider = (!expanded).then(|| key.clone());
                                cx.notify();
                            })))
                            .when(expanded, |d| d.child(column().px(px(14.)).pb_3().gap_1()
                                .child(secondary(format!("{} · {}", p.driver, version_line(p))))
                                .child(secondary(if needs_setup {
                                    "Sign in on this server in desktop Settings → Providers, then refresh server data here."
                                } else {
                                    "Manage this account on the server in desktop Settings → Providers."
                                }))))
                    }))
            }).child(self.refresh_row(env, cx));
            body = body.child(section(label_for(env), accounts));
        }
        body.when(!found, |d| {
            d.child(secondary("Connect an environment to view providers."))
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::tests::{draw, tap};
    use crate::environment_settings::Info;
    use serde_json::json;

    #[gpui::test]
    fn environment_disclosures_do_not_toggle_the_adjacent_connection(
        cx: &mut gpui::TestAppContext,
    ) {
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(320.), px(844.)));
            let mut app = App::new(commands, window, cx);
            for owner in [1, 2] {
                let mut env = Environment::new(owner, format!("https://{owner}.test"));
                env.status = Status::Connected;
                env.info = Some(Box::new(Info::decode(&json!({
                    "environment": {"label":format!("Long development machine name {owner}")}
                }))));
                app.environments.push(env);
            }
            app.screen = Screen::SettingsPage(settings::Page::Environments);
            app
        });
        draw(cx);
        let details = cx.debug_bounds("environment-detail-2").unwrap();
        assert!(cx.debug_bounds("disconnect-2").unwrap().right() <= details.left());
        tap(cx, "environment-detail-2");
        assert!(view.read_with(cx, |app, _| {
            app.screen == Screen::SettingsPage(settings::Page::Environment(2))
        }));
        tap(cx, "settings-back");
        for (selector, expected) in [
            ("pr-routing-2", Some(2)),
            ("pr-routing-1", Some(1)),
            ("pr-routing-1", None),
        ] {
            tap(cx, selector);
            assert_eq!(
                view.read_with(cx, |app, _| app.environment_settings.routing),
                expected
            );
        }
        assert!(calls.is_empty());
    }

    #[gpui::test]
    fn providers_refresh_only_the_selected_readable_environment(cx: &mut gpui::TestAppContext) {
        let (commands, calls) = async_channel::unbounded();
        let (view, ref mut cx) = cx.add_window_view(|window, cx| {
            window.resize(gpui::size(px(390.), px(844.)));
            let mut app = App::new(commands, window, cx);
            for owner in [1, 2] {
                let mut env = Environment::new(owner, format!("https://{owner}.test"));
                env.status = Status::Connected;
                env.access = Access { epoch: owner + 10, read: true, ..Default::default() };
                env.info = Some(Box::new(Info::decode(&json!({
                    "providers":[{"instanceId":"same","driver":"codex","auth":{"status":"authenticated"}}]
                }))));
                app.environments.push(env);
            }
            app.filter = Some(1);
            app.settings.owner = Some(2);
            app.settings_page(settings::Page::Providers, cx);
            app
        });
        draw(cx);
        assert!(cx.debug_bounds("provider-1-same").is_none());
        tap(cx, "provider-2-same");
        tap(cx, "refresh-environment-2");
        assert!(matches!(
            calls.try_recv(),
            Ok((2, Command::RefreshEnvironment { epoch: 12 }))
        ));
        view.update(cx, |app, cx| {
            app.environments[1].access.read = false;
            cx.notify();
        });
        draw(cx);
        assert!(cx.debug_bounds("provider-2-same").is_none());
        assert!(cx.debug_bounds("refresh-environment-2").is_none());
        assert!(calls.is_empty());
    }
}
