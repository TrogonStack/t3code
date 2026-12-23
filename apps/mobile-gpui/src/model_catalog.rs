//! The models each provider offers and the settings that decide which of them a thread may pick.

use crate::compose::Model as Pick;
use crate::thread_controls::MODES;
use serde_json::{Value, json};
use unicode_normalization::UnicodeNormalization;

mod names;
mod notice;
pub mod options;

pub use names::short as short_name;
pub use notice::Updates;
pub use options::Descriptor;

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    pub refreshes: bool,
    providers: Vec<Provider>,
    /// None until the server keeps favorites itself.
    favorites: Option<Vec<(String, String)>>,
    instances: Value,
    overrides: Value,
    organization: Option<String>,
    ceiling: Option<String>,
}

#[derive(Clone, Debug)]
pub struct Provider {
    pub instance: String,
    pub driver: String,
    pub label: String,
    enabled: bool,
    installed: bool,
    signed_out: bool,
    unavailable: bool,
    allowed: bool,
    models: Vec<Offer>,
    workspaces: Vec<(String, Vec<Offer>)>,
    sub_providers: Vec<SubProvider>,
    modes: Vec<String>,
    group: Option<String>,
    advisory: Option<Advisory>,
    updates: Updates,
    sharing: Option<Sharing>,
    hidden: Vec<String>,
    order: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SubProvider {
    pub name: String,
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Advisory {
    pub broken: bool,
    pub message: String,
}

/// A ChatGPT account that lends its plan to this provider.
#[derive(Clone, Debug, PartialEq)]
pub struct Sharing {
    pub email: Option<String>,
}

#[derive(Clone, Debug)]
struct Offer {
    slug: String,
    name: String,
    short: Option<String>,
    sub: Option<String>,
    custom: bool,
    default: bool,
    legacy: bool,
    aliases: Vec<String>,
    descriptors: Vec<Descriptor>,
}

/// One model as the picker lists it.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub pick: Pick,
    pub driver: String,
    pub name: String,
    pub short: Option<String>,
    pub provider: String,
    pub sub: String,
    pub hidden: bool,
    pub can_hide: bool,
    pub default: bool,
    pub legacy: bool,
    pub unavailable: bool,
    pub descriptors: Vec<Descriptor>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Group {
    pub instance: String,
    pub driver: String,
    pub label: String,
    pub entries: Vec<Entry>,
    pub sub_providers: Vec<SubProvider>,
    pub updates: Updates,
}

/// Where a pick would run.
#[derive(Clone, Copy, Default)]
pub struct Place<'a> {
    pub project: &'a str,
    pub cwd: Option<&'a str>,
    /// A thread that cannot change providers names its own instance here.
    pub lock: Option<&'a str>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Mode {
    pub id: &'static str,
    pub label: &'static str,
    pub description: String,
    pub disabled: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Unavailable {
    NotAllowed {
        organization: Option<String>,
        provider: String,
    },
    TurnedOff,
    Antigravity,
}

fn text(value: &Value) -> Option<String> {
    let text = value.as_str()?.trim();
    (!text.is_empty()).then(|| text.to_owned())
}

fn list(value: &Value) -> impl Iterator<Item = &Value> {
    value.as_array().into_iter().flatten()
}

fn strings(value: &Value) -> Vec<String> {
    list(value).filter_map(text).collect()
}

impl Offer {
    fn decode(value: &Value, driver: &str) -> Option<Self> {
        let slug = text(&value["slug"])?;
        let name = text(&value["name"]).unwrap_or_else(|| slug.clone());
        let short = text(&value["shortName"]).or_else(|| names::short(&name, driver));
        Some(Self {
            slug,
            short,
            name,
            sub: text(&value["subProvider"]),
            custom: value["isCustom"] == true,
            default: value["isDefault"] == true,
            legacy: value["isLegacy"] == true,
            aliases: strings(&value["aliases"]),
            descriptors: options::decode(&value["capabilities"]["optionDescriptors"]),
        })
    }

    fn answers(&self, slug: &str) -> bool {
        self.aliases.iter().any(|alias| alias == slug)
    }
}

/// An exact slug wins over another model that lists it as an alias.
fn resolve<'a>(models: &'a [Offer], slug: &str) -> Option<&'a Offer> {
    models
        .iter()
        .find(|model| model.slug == slug)
        .or_else(|| models.iter().find(|model| model.answers(slug)))
}

impl Provider {
    fn decode(value: &Value, config: &Value) -> Option<Self> {
        let instance = text(&value["instanceId"])?;
        let driver = text(&value["driver"]).unwrap_or_else(|| instance.clone());
        let label = text(&value["displayName"]).unwrap_or_else(|| {
            match driver.as_str() {
                "codex" => "Codex",
                "claudeAgent" => "Claude",
                "pi" => "Pi",
                _ => &instance,
            }
            .to_owned()
        });
        let allowed = &config["managedPolicy"]["limits"]["providers"]["allowedDrivers"];
        let offers = |models: &Value| -> Vec<Offer> {
            list(models)
                .filter_map(|model| Offer::decode(model, &driver))
                .collect()
        };
        let preferences = &config["settings"]["providerModelPreferences"][&instance];
        let advisory = &value["compatibilityAdvisory"];
        let auth = &value["auth"];
        Some(Self {
            enabled: value["enabled"] == true,
            installed: value["installed"] != false,
            signed_out: auth["status"] == "unauthenticated",
            unavailable: value["availability"] == "unavailable",
            allowed: allowed.is_null() || list(allowed).any(|entry| *entry == driver.as_str()),
            models: offers(&value["models"]),
            workspaces: list(&value["workspaceSnapshots"])
                .filter(|snapshot| snapshot["models"].is_array())
                .filter_map(|snapshot| Some((text(&snapshot["cwd"])?, offers(&snapshot["models"]))))
                .collect(),
            sub_providers: list(&value["subProviders"])
                .filter_map(|entry| {
                    Some(SubProvider {
                        name: text(&entry["name"])?,
                        reason: text(&entry["unavailableReason"]),
                    })
                })
                .collect(),
            modes: strings(&value["supportedRuntimeModes"]),
            group: text(&value["continuation"]["groupKey"]),
            advisory: matches!(advisory["status"].as_str(), Some("unsupported" | "broken"))
                .then(|| {
                    Some(Advisory {
                        broken: advisory["status"] == "broken",
                        message: text(&advisory["message"])?,
                    })
                })
                .flatten(),
            updates: Updates::decode(value),
            sharing: (auth["status"] == "authenticated" && auth["subscriptionSharing"] == true)
                .then(|| Sharing {
                    email: text(&auth["email"]),
                }),
            hidden: strings(&preferences["hiddenModels"]),
            order: strings(&preferences["modelOrder"]),
            instance,
            driver,
            label,
        })
    }

    fn models(&self, cwd: Option<&str>) -> &[Offer] {
        self.workspaces
            .iter()
            .find(|(path, _)| Some(path.as_str()) == cwd)
            .map_or(&self.models, |(_, models)| models)
    }

    fn entry(&self, offer: &Offer, hidden: bool) -> Entry {
        Entry {
            pick: Pick {
                instance_id: self.instance.clone(),
                slug: offer.slug.clone(),
                label: format!("{} · {}", self.label, offer.name),
                options: vec![],
            },
            driver: self.driver.clone(),
            name: offer.name.clone(),
            short: offer.short.clone(),
            provider: self.label.clone(),
            sub: offer.sub.clone().unwrap_or_default(),
            hidden,
            can_hide: !offer.custom,
            default: offer.default,
            legacy: offer.legacy,
            unavailable: false,
            descriptors: offer.descriptors.clone(),
        }
    }

    fn reachable(&self) -> bool {
        self.allowed
            && self.installed
            && !self.signed_out
            && !(self.driver == "antigravity" && self.unavailable)
    }
}

fn mode_rank(mode: &str) -> usize {
    MODES
        .iter()
        .position(|known| *known == mode)
        .unwrap_or_default()
}

impl Catalog {
    pub fn decode(config: &Value) -> Self {
        let settings = &config["settings"];
        let policy = &config["managedPolicy"];
        Self {
            refreshes: config["environment"]["capabilities"]["modelCatalogRefresh"] == true,
            providers: list(&config["providers"])
                .filter_map(|provider| Provider::decode(provider, config))
                .collect(),
            favorites: settings["favorites"].as_array().map(|saved| {
                saved
                    .iter()
                    .filter_map(|entry| Some((text(&entry["provider"])?, text(&entry["model"])?)))
                    .collect()
            }),
            instances: settings["providerInstances"].clone(),
            overrides: settings["projectSettingsOverrides"].clone(),
            organization: text(&policy["organization"]),
            ceiling: text(&policy["limits"]["maxRuntimeMode"]),
        }
    }

    pub fn provider(&self, instance: &str) -> Option<&Provider> {
        self.providers
            .iter()
            .find(|provider| provider.instance == instance)
    }

    fn enabled(&self, provider: &Provider, project: &str) -> bool {
        let instance = &self.instances[&provider.instance];
        if provider.driver == "grok" {
            return false;
        }
        if let Some(chosen) =
            self.overrides[project]["providerInstances"][&provider.instance]["enabled"].as_bool()
        {
            return chosen;
        }
        instance["enabled"] != false
            && instance["config"]["enabled"] != false
            && (provider.enabled || instance["enabled"] == true)
    }

    /// Whether the server accepts a launch or a message with this model.
    pub fn offers(&self, project: &str, pick: &Pick) -> bool {
        self.provider(&pick.instance_id).is_some_and(|provider| {
            provider.reachable()
                && self.enabled(provider, project)
                && !provider.updates.needs(&pick.slug)
                && provider
                    .workspaces
                    .iter()
                    .map(|(_, models)| models)
                    .chain([&provider.models])
                    .any(|models| resolve(models, &pick.slug).is_some())
        })
    }

    fn switchable(&self, provider: &Provider, lock: Option<&str>) -> bool {
        let Some(lock) = lock.filter(|lock| *lock != provider.instance) else {
            return true;
        };
        let Some(own) = self.provider(lock) else {
            return false;
        };
        own.driver == provider.driver
            && match &own.group {
                Some(group) => provider.group.as_ref() == Some(group),
                None => provider.driver != "antigravity",
            }
    }

    /// `current` keeps its options, and is listed even where the catalog no longer has it.
    pub fn groups(&self, place: Place, current: Option<&Pick>, with_hidden: bool) -> Vec<Group> {
        let mut groups: Vec<Group> = self
            .providers
            .iter()
            .filter(|provider| {
                provider.reachable()
                    && self.enabled(provider, place.project)
                    && self.switchable(provider, place.lock)
            })
            .map(|provider| {
                let mut entries: Vec<_> = provider
                    .models(place.cwd)
                    .iter()
                    .filter_map(|offer| {
                        let hidden = !offer.custom && provider.hidden.contains(&offer.slug);
                        (with_hidden || !hidden).then(|| provider.entry(offer, hidden))
                    })
                    .collect();
                if !provider.order.is_empty() {
                    entries.sort_by_key(|entry| {
                        provider
                            .order
                            .iter()
                            .position(|slug| *slug == entry.pick.slug)
                            .unwrap_or(usize::MAX)
                    });
                }
                Group {
                    instance: provider.instance.clone(),
                    driver: provider.driver.clone(),
                    label: provider.label.clone(),
                    sub_providers: provider.sub_providers.clone(),
                    updates: provider.updates.clone(),
                    entries,
                }
            })
            .collect();
        if let Some(current) = current
            && place.lock.is_none_or(|lock| lock == current.instance_id)
        {
            self.keep(&mut groups, place, current);
        }
        groups.retain(|group| !group.entries.is_empty() || group.updates.any());
        groups
    }

    fn keep(&self, groups: &mut Vec<Group>, place: Place, current: &Pick) {
        let provider = self.provider(&current.instance_id);
        let offer =
            provider.and_then(|provider| resolve(provider.models(place.cwd), &current.slug));
        let slug = offer.map_or(&current.slug, |offer| &offer.slug);
        let options = match offer {
            Some(offer) if provider.is_none_or(|p| p.driver != "antigravity") => {
                options::explicit(&offer.descriptors, &current.options)
            }
            _ => current.options.clone(),
        };
        let blocked = self.unavailable(place, current).is_some()
            || provider.is_some_and(|provider| provider.updates.needs(slug));
        let group = groups
            .iter_mut()
            .find(|group| group.instance == current.instance_id);
        if let Some(entry) = group.as_ref().and_then(|group| {
            group
                .entries
                .iter()
                .position(|entry| entry.pick.slug == *slug)
        }) {
            if let Some(group) = group {
                group.entries[entry].pick.options = options;
                group.entries[entry].unavailable |= blocked;
            }
            return;
        }
        if provider.is_some_and(|provider| provider.hidden.contains(slug))
            && offer.is_some_and(|offer| !offer.custom)
        {
            return;
        }
        let label = provider.map_or_else(
            || {
                text(&self.instances[&current.instance_id]["displayName"])
                    .unwrap_or_else(|| current.instance_id.clone())
            },
            |provider| provider.label.clone(),
        );
        let driver = provider.map_or_else(
            || {
                text(&self.instances[&current.instance_id]["driver"])
                    .unwrap_or_else(|| current.instance_id.clone())
            },
            |provider| provider.driver.clone(),
        );
        let name = offer.map_or_else(|| slug.clone(), |offer| offer.name.clone());
        let entry = Entry {
            pick: Pick {
                instance_id: current.instance_id.clone(),
                slug: slug.clone(),
                label: format!("{label} · {name}"),
                options,
            },
            short: offer
                .and_then(|offer| offer.short.clone())
                .or_else(|| names::short(&name, &driver)),
            name,
            sub: offer
                .and_then(|offer| offer.sub.clone())
                .unwrap_or_default(),
            provider: label.clone(),
            driver: driver.clone(),
            hidden: false,
            can_hide: offer.is_some_and(|offer| !offer.custom),
            default: false,
            legacy: offer.is_some_and(|offer| offer.legacy),
            unavailable: blocked,
            descriptors: offer
                .map(|offer| offer.descriptors.clone())
                .unwrap_or_default(),
        };
        match group {
            Some(group) => group.entries.push(entry),
            None => groups.push(Group {
                instance: current.instance_id.clone(),
                driver,
                label,
                entries: vec![entry],
                sub_providers: vec![],
                updates: Updates::default(),
            }),
        }
    }

    pub fn entry(&self, place: Place, pick: &Pick) -> Option<Entry> {
        let mut groups = vec![];
        self.keep(&mut groups, place, pick);
        groups.pop()?.entries.pop()
    }

    /// Why a model the thread already uses cannot run now.
    pub fn unavailable(&self, place: Place, pick: &Pick) -> Option<Unavailable> {
        let provider = self.provider(&pick.instance_id);
        let driver = provider.map_or_else(
            || text(&self.instances[&pick.instance_id]["driver"]),
            |provider| Some(provider.driver.clone()),
        );
        if let Some(provider) = provider.filter(|provider| !provider.allowed) {
            return Some(Unavailable::NotAllowed {
                organization: self.organization.clone(),
                provider: provider.label.clone(),
            });
        }
        let refused = self.overrides[place.project]["providerInstances"][&pick.instance_id]["enabled"]
            == false;
        if refused || provider.is_some_and(|provider| !self.enabled(provider, place.project)) {
            return Some(Unavailable::TurnedOff);
        }
        let missing = driver.as_deref() == Some("antigravity")
            && provider.is_none_or(|provider| {
                !provider.reachable() || resolve(provider.models(place.cwd), &pick.slug).is_none()
            });
        missing.then_some(Unavailable::Antigravity)
    }

    pub fn advisory(&self, instance: &str) -> Option<&Advisory> {
        self.provider(instance)?.advisory.as_ref()
    }

    pub fn sharing(&self, instance: &str) -> Option<&Sharing> {
        self.provider(instance)?.sharing.as_ref()
    }

    /// Every mode the provider can run. One above the managed ceiling is listed, but not offered.
    pub fn modes(&self, instance: &str) -> Vec<Mode> {
        let supported = self
            .provider(instance)
            .map_or(&[][..], |provider| &provider.modes);
        let limit = self.ceiling_message();
        [
            ("Supervised", "Ask before commands and file changes."),
            (
                "Auto-accept edits",
                "Auto-approve edits, ask before other actions.",
            ),
            (
                "Auto",
                "Supported providers approve routine actions; others still ask.",
            ),
            ("Full access", "Allow commands and edits without prompts."),
        ]
        .into_iter()
        .zip(MODES)
        .filter(|(_, id)| supported.is_empty() || supported.iter().any(|mode| mode == id))
        .map(|((label, description), id)| Mode {
            id,
            label,
            description: description.into(),
            disabled: limit.is_some() && self.above_ceiling(id),
        })
        .collect()
    }

    pub fn above_ceiling(&self, mode: &str) -> bool {
        self.ceiling
            .as_ref()
            .is_some_and(|ceiling| mode_rank(mode) > mode_rank(ceiling))
    }

    pub fn organization(&self) -> &str {
        self.organization.as_deref().unwrap_or("Your organization")
    }

    pub fn ceiling_message(&self) -> Option<&'static str> {
        Some(match mode_rank(self.ceiling.as_ref()?) {
            0 => "{organization} limits threads to Supervised.",
            1 => "{organization} limits threads to Auto-accept edits.",
            2 => "{organization} limits threads to Auto.",
            _ => "{organization} limits threads to Full access.",
        })
    }

    pub fn is_favorite(&self, pick: &Pick) -> bool {
        self.favorites.iter().flatten().any(|(instance, slug)| {
            *instance == pick.instance_id && self.same_model(instance, slug, &pick.slug)
        })
    }

    fn same_model(&self, instance: &str, saved: &str, slug: &str) -> bool {
        saved == slug
            || self
                .provider(instance)
                .and_then(|provider| resolve(&provider.models, saved))
                .is_some_and(|model| model.slug == slug)
    }

    /// Unstarring also drops the older names under which the model was starred.
    pub fn favorite_patch(&self, pick: &Pick, favorite: bool) -> Value {
        let mut names = vec![pick.slug.clone()];
        if !favorite {
            for (instance, slug) in self.favorites.iter().flatten() {
                if *instance == pick.instance_id
                    && self.same_model(instance, slug, &pick.slug)
                    && !names.contains(slug)
                {
                    names.push(slug.clone());
                }
            }
        }
        let changes: Vec<_> = names
            .iter()
            .map(|slug| json!({"provider":pick.instance_id,"model":slug,"favorite":favorite}))
            .collect();
        let mut patch = json!({"setModelFavorites":changes});
        if self.favorites.is_none() {
            patch["migrateModelPreferences"] = json!({"favorites":[]});
        }
        patch
    }
}

pub fn hidden_patch(pick: &Pick, hidden: bool) -> Value {
    json!({"setModelsHidden":[{"provider":pick.instance_id,"model":pick.slug,"hidden":hidden}]})
}

#[derive(Clone, Copy, Default)]
pub struct Search<'a> {
    pub query: &'a str,
    pub favorites_only: bool,
    pub legacy: bool,
}

fn folded(text: &str) -> String {
    text.trim().nfc().collect::<String>().to_lowercase()
}

impl Entry {
    fn matches(&self, query: &str) -> bool {
        query.is_empty()
            || [&self.name, &self.sub, &self.pick.slug, &self.provider]
                .into_iter()
                .any(|part| folded(part).contains(query))
    }
}

/// The rows of one provider. Older models stay out unless something asks for them.
pub fn visible<'a>(
    group: &'a Group,
    search: Search,
    is_favorite: impl Fn(&Entry) -> bool,
    is_shown: impl Fn(&Entry) -> bool,
) -> Vec<&'a Entry> {
    let query = folded(search.query);
    let mut rows: Vec<_> = group
        .entries
        .iter()
        .filter(|entry| entry.matches(&query))
        .filter(|entry| {
            let favorite = is_favorite(entry);
            (!search.favorites_only || favorite)
                && (!entry.legacy
                    || search.legacy
                    || search.favorites_only
                    || !query.is_empty()
                    || favorite
                    || is_shown(entry))
        })
        .collect();
    rows.sort_by_key(|entry| !is_favorite(entry));
    rows
}

/// Starred models whose backend can run right now.
pub fn favorites(groups: &[Group], is_favorite: impl Fn(&Entry) -> bool) -> Vec<&Entry> {
    groups
        .iter()
        .flat_map(|group| {
            group.entries.iter().filter(|entry| {
                !group
                    .sub_providers
                    .iter()
                    .any(|sub| sub.name == entry.sub && sub.reason.is_some())
            })
        })
        .filter(|entry| is_favorite(entry))
        .collect()
}

pub fn limit_message(reason: &str) -> &'static str {
    match reason {
        "managed-settings" => "Your organization's Claude settings turn auto mode off.",
        "user-settings" => "Your Claude settings turn auto mode off.",
        "project-settings" => "This project's Claude settings turn auto mode off.",
        _ => "Claude's settings turn auto mode off.",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(instance: &str, slug: &str) -> Pick {
        Pick {
            instance_id: instance.into(),
            slug: slug.into(),
            label: String::new(),
            options: vec![],
        }
    }

    fn catalog() -> Catalog {
        Catalog::decode(&json!({
            "managedPolicy":{"organization":"Acme","limits":{"maxRuntimeMode":"auto"}},
            "settings":{
                "favorites":[{"provider":"claude","model":"old-opus"},{"provider":"claude","model":"opus"}],
                "providerInstances":{"off":{"driver":"codex","enabled":false}},
                "providerModelPreferences":{"claude":{"hiddenModels":["haiku"],"modelOrder":["sonnet"]}},
                "projectSettingsOverrides":{"p":{"providerInstances":{"codex":{"enabled":false}}}}
            },
            "providers":[
                {"instanceId":"claude","driver":"claudeAgent","enabled":true,
                 "supportedRuntimeModes":["approval-required","full-access"],
                 "models":[{"slug":"opus","name":"Claude Opus 5","aliases":["old-opus"]},
                           {"slug":"sonnet","name":"Claude Sonnet 5"},
                           {"slug":"haiku","name":"Claude Haiku 5"},
                           {"slug":"classic","name":"Claude 3","isLegacy":true}],
                 "workspaceSnapshots":[{"cwd":"/w","models":[{"slug":"local","name":"Local"}]}]},
                {"instanceId":"claude-2","driver":"claudeAgent","enabled":true,
                 "continuation":{"groupKey":"home-2"},"models":[{"slug":"opus","name":"Claude Opus 5"}]},
                {"instanceId":"codex","driver":"codex","enabled":true,"models":[{"slug":"gpt","name":"GPT-5"}]},
                {"instanceId":"off","driver":"codex","enabled":false,"models":[{"slug":"gpt","name":"GPT-5"}]}
            ]
        }))
    }

    fn slugs(groups: &[Group]) -> Vec<String> {
        groups
            .iter()
            .flat_map(|group| &group.entries)
            .map(|entry| format!("{}:{}", entry.pick.instance_id, entry.pick.slug))
            .collect()
    }

    #[test]
    fn a_started_thread_only_sees_models_it_can_continue_with() {
        let catalog = catalog();
        let place = |project, lock| Place {
            project,
            cwd: None,
            lock,
        };
        let all = catalog.groups(place("p", None), None, false);
        assert_eq!(
            slugs(&all),
            [
                "claude:sonnet",
                "claude:opus",
                "claude:classic",
                "claude-2:opus"
            ]
        );
        let same_driver = catalog.groups(place("q", Some("claude")), None, false);
        assert_eq!(same_driver.len(), 2);
        let grouped = catalog.groups(place("q", Some("claude-2")), None, false);
        assert_eq!(slugs(&grouped), ["claude-2:opus"]);
    }

    #[test]
    fn a_thread_keeps_a_model_the_catalog_lost_but_not_a_hidden_one() {
        let catalog = catalog();
        let place = Place {
            cwd: Some("/w"),
            ..Place::default()
        };
        let groups = catalog.groups(place, Some(&pick("claude", "gone")), false);
        assert_eq!(slugs(&groups)[..2], ["claude:local", "claude:gone"]);
        let home = catalog.groups(Place::default(), Some(&pick("claude", "haiku")), false);
        assert!(!slugs(&home).contains(&"claude:haiku".to_owned()));
        let alias = catalog.groups(Place::default(), Some(&pick("claude", "old-opus")), false);
        assert_eq!(slugs(&alias).len(), 5);
        let place = Place {
            project: "p",
            ..Place::default()
        };
        assert_eq!(
            catalog.unavailable(place, &pick("codex", "gpt")),
            Some(Unavailable::TurnedOff)
        );
        assert!(!catalog.offers("p", &pick("codex", "gpt")));
        assert!(catalog.offers("q", &pick("codex", "gpt")));
    }

    #[test]
    fn unstarring_clears_older_names_and_search_reaches_legacy_models() {
        let catalog = catalog();
        let opus = pick("claude", "opus");
        assert!(catalog.is_favorite(&opus));
        let patch = catalog.favorite_patch(&opus, false);
        assert_eq!(patch["setModelFavorites"][1]["model"], "old-opus");
        assert!(patch.get("migrateModelPreferences").is_none());
        let groups = catalog.groups(Place::default(), None, false);
        let rows = |search| {
            visible(
                &groups[0],
                search,
                |entry| catalog.is_favorite(&entry.pick),
                |_| false,
            )
            .iter()
            .map(|entry| entry.pick.slug.clone())
            .collect::<Vec<_>>()
        };
        assert_eq!(rows(Search::default()), ["opus", "sonnet"]);
        assert_eq!(
            rows(Search {
                query: "claude 3",
                ..Search::default()
            }),
            ["classic"]
        );
    }

    #[test]
    fn modes_above_the_managed_ceiling_are_listed_but_not_offered() {
        let catalog = catalog();
        let modes: Vec<_> = catalog
            .modes("claude")
            .iter()
            .map(|mode| (mode.id, mode.disabled))
            .collect();
        assert_eq!(modes, [("approval-required", false), ("full-access", true)]);
        assert_eq!(
            catalog.ceiling_message(),
            Some("{organization} limits threads to Auto.")
        );
    }
}
