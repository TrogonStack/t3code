//! What the server says about its models, for naming the ones a thread ran on. The rules follow
//! `packages/client-runtime/src/handoff.ts`.

use crate::{environment_settings::Provider, model_catalog::short_name, net::transcript::Run};
use serde_json::Value;

const DEFAULT_CHOICE: &str = "t3:default";
const EFFORTS: [&str; 8] = [
    "reasoningEffort",
    "effort",
    "reasoning",
    "variant",
    "reasoning_effort",
    "thinking_level",
    "thought_level",
    "thinking",
];

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Selection {
    pub instance: String,
    pub model: String,
    pub options: Vec<(String, String)>,
}

impl Selection {
    pub fn read(value: &Value) -> Option<Self> {
        Some(Self {
            instance: value["instanceId"].as_str()?.into(),
            model: value["model"].as_str()?.into(),
            options: value["options"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|option| {
                    Some((
                        option["id"].as_str()?.into(),
                        option["value"].as_str()?.into(),
                    ))
                })
                .collect(),
        })
    }

    fn option(&self, id: &str) -> Option<&str> {
        let (_, value) = self.options.iter().find(|(key, _)| key == id)?;
        Some(value)
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Offer {
    pub slug: String,
    pub name: String,
    /// The provider behind this one that runs the model.
    pub backend: Option<String>,
    pub legacy: bool,
    short: Option<String>,
    effort: Option<Effort>,
}

#[derive(Clone, PartialEq, Debug)]
struct Effort {
    id: String,
    choices: Vec<(String, String)>,
    current: Option<String>,
}

impl Effort {
    fn read(descriptor: &Value) -> Option<Self> {
        let id = descriptor["id"].as_str()?;
        if descriptor["type"] != "select"
            || (descriptor["role"] != "reasoning" && !EFFORTS.contains(&id))
        {
            return None;
        }
        let options = descriptor["options"].as_array()?;
        Some(Self {
            id: id.into(),
            choices: options
                .iter()
                .filter_map(|option| {
                    Some((
                        option["id"].as_str()?.into(),
                        option["label"].as_str()?.into(),
                    ))
                })
                .collect(),
            current: descriptor["currentValue"]
                .as_str()
                .filter(|value| !value.is_empty())
                .or_else(|| {
                    options
                        .iter()
                        .find(|option| option["isDefault"] == true)
                        .and_then(|option| option["id"].as_str())
                })
                .map(str::to_owned),
        })
    }

    fn of<'a>(&'a self, selection: &'a Selection) -> Option<(&'a str, &'a str)> {
        let value = match selection.option(&self.id) {
            Some(value) => value,
            None if self.id == "variant" => self
                .choices
                .iter()
                .find(|(id, _)| id == DEFAULT_CHOICE)
                .map(|(id, _)| id.as_str())?,
            None => self.current.as_deref()?,
        };
        let label = self
            .choices
            .iter()
            .find(|(id, _)| id == value)
            .map_or_else(|| stated(value), |(_, label)| label);
        Some((value, label))
    }
}

pub fn offers(provider: &Value) -> Vec<Offer> {
    let driver = provider["driver"].as_str().unwrap_or_default();
    provider["models"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|model| {
            let text = |key: &str| {
                let text = model[key].as_str().map(str::trim);
                text.filter(|text| !text.is_empty())
            };
            let slug = text("slug")?;
            let name = text("name").unwrap_or(slug);
            Some(Offer {
                slug: slug.into(),
                name: name.into(),
                backend: text("subProvider").map(str::to_owned),
                legacy: model["isLegacy"] == true,
                short: text("shortName")
                    .map(str::to_owned)
                    .or_else(|| short_name(name, driver)),
                effort: model["capabilities"]["optionDescriptors"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .find_map(Effort::read),
            })
        })
        .collect()
}

fn stated(value: &str) -> &str {
    if value == DEFAULT_CHOICE {
        "Default"
    } else {
        value
    }
}

fn offer<'a>(providers: &'a [Provider], instance: &str, model: &str) -> Option<&'a Offer> {
    providers
        .iter()
        .find(|p| p.instance == instance)?
        .models
        .iter()
        .find(|offer| offer.slug == model)
}

fn effort<'a>(providers: &'a [Provider], selection: &'a Selection) -> Option<(&'a str, &'a str)> {
    match offer(providers, &selection.instance, &selection.model) {
        Some(offer) => offer.effort.as_ref()?.of(selection),
        None => EFFORTS
            .iter()
            .find_map(|id| selection.option(id))
            .map(|value| (value, stated(value))),
    }
}

pub fn model_name(providers: &[Provider], instance: &str, model: &str) -> String {
    offer(providers, instance, model)
        .map_or(model, |offer| offer.short.as_deref().unwrap_or(&offer.name))
        .to_owned()
}

/// `formatModelSlugName` in `packages/shared/src/model.ts`, for a model no provider lists.
fn slug_name(slug: &str) -> String {
    use std::sync::LazyLock;
    static GPT: LazyLock<regex::Regex> =
        LazyLock::new(|| regex::Regex::new(r"(?i)^gpt-\d").unwrap());
    static KNOWN: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(claude-(opus|sonnet|haiku|fable)|gemini|grok|composer)-\d")
            .unwrap()
    });
    static VERSION: LazyLock<regex::Regex> = LazyLock::new(|| {
        regex::Regex::new(r"(?i)^(claude-[a-z]+-\d+)-(\d{1,2})(-.*|\[.*)?$").unwrap()
    });
    let (prefix, name) = slug.split_at(slug.rfind('/').map_or(0, |at| at + 1));
    let raised = |part: &str| {
        let mut letters = part.chars();
        letters.next().map_or_else(String::new, |first| {
            first.to_uppercase().chain(letters).collect()
        })
    };
    if GPT.is_match(name) {
        let parts: Vec<String> = name.split('-').skip(1).map(raised).collect();
        return format!("{prefix}GPT-{}", parts.join("-"));
    }
    if !KNOWN.is_match(name) {
        return slug.to_owned();
    }
    let name = VERSION.replace(name, "$1.$2$3");
    let parts: Vec<String> = name.split('-').map(raised).collect();
    format!("{prefix}{}", parts.join(" "))
}

/// What a subagent runs on, such as "Opus 5 · High", or None when nothing says.
pub fn agent_model(
    providers: &[Provider],
    instance: &str,
    reported: Option<&str>,
    selection: Option<&Selection>,
) -> Option<(String, Option<String>)> {
    let slug = reported
        .or(selection.map(|selection| selection.model.trim()))
        .filter(|slug| !slug.is_empty())?;
    let name = offer(providers, instance, slug).map_or_else(
        || slug_name(slug),
        |offer| offer.short.as_ref().unwrap_or(&offer.name).clone(),
    );
    let effort = selection
        .filter(|selection| {
            selection.model.trim() == slug && providers.iter().any(|p| p.instance == instance)
        })
        .and_then(|selection| match offer(providers, instance, slug) {
            Some(offer) => offer.effort.as_ref()?.of(selection).map(|(_, label)| label),
            None => EFFORTS
                .iter()
                .filter_map(|id| selection.option(id))
                .find(|value| !value.is_empty() && *value != DEFAULT_CHOICE),
        });
    Some((name, effort.map(str::to_owned)))
}

/// What a model switch changed, such as "Sonnet high → Opus low".
pub fn switched(providers: &[Provider], from: &Selection, to: &Selection) -> Option<String> {
    let changed = from.model != to.model;
    let efforts = effort(providers, from)
        .zip(effort(providers, to))
        .filter(|(from, to)| from.0 != to.0)
        .map(|(from, to)| (from.1, to.1));
    if !changed && efforts.is_none() {
        return None;
    }
    let side = |selection: &Selection, effort: Option<&str>| {
        let model = changed
            .then(|| model_name(providers, &selection.instance, &selection.model))
            .into_iter();
        model
            .chain(effort.map(str::to_owned))
            .collect::<Vec<_>>()
            .join(" ")
    };
    Some(format!(
        "{} → {}",
        side(from, efforts.map(|e| e.0)),
        side(to, efforts.map(|e| e.1))
    ))
}

/// The account and model on one side of a context handoff.
#[derive(Clone, PartialEq, Debug)]
pub struct End {
    pub instance: String,
    pub model: Option<String>,
}

impl From<&Selection> for End {
    fn from(selection: &Selection) -> Self {
        Self {
            instance: selection.instance.clone(),
            model: Some(selection.model.clone()),
        }
    }
}

#[derive(Clone, PartialEq, Debug)]
pub struct Handoff {
    /// Servers before `fromModelSelections` name only the account.
    pub from: Vec<End>,
    pub to: End,
}

impl Handoff {
    pub fn read(item: &Value) -> Option<Self> {
        let list = |key: &str| item[key].as_array().into_iter().flatten();
        let mut from: Vec<End> = list("fromModelSelections")
            .filter_map(Selection::read)
            .map(|selection| End::from(&selection))
            .collect();
        if from.is_empty() {
            from = list("fromProviderInstanceIds")
                .filter_map(|id| {
                    Some(End {
                        instance: id.as_str()?.into(),
                        model: None,
                    })
                })
                .collect();
        }
        Some(Self {
            from,
            to: End {
                instance: item["toProviderInstanceId"].as_str()?.into(),
                model: item["toModel"].as_str().map(str::to_owned),
            },
        })
    }

    pub fn resolve<'a>(
        &self,
        run: Option<&Run>,
        runs: impl Iterator<Item = &'a Run> + Clone,
    ) -> Self {
        let mut ends = self.clone();
        for end in ends.from.iter_mut().filter(|end| end.model.is_none()) {
            end.model = runs
                .clone()
                .filter(|other| {
                    other.instance == end.instance
                        && run.is_none_or(|run| other.ordinal < run.ordinal)
                })
                .max_by_key(|other| other.ordinal)
                .map(|other| other.selection.model.clone());
        }
        if ends.to.model.is_none() {
            ends.to.model = run
                .filter(|run| run.instance == ends.to.instance)
                .map(|run| run.selection.model.clone());
        }
        ends
    }
}

/// The handoff that the next message will cause. `side` tells the runs of a scheduled task,
/// which leave the thread's own session in place.
pub fn pending_handoff<'a>(
    providers: &[Provider],
    runs: impl Iterator<Item = &'a Run>,
    side: impl Fn(&Run) -> bool,
    next: &Selection,
) -> Option<Handoff> {
    let mut runs: Vec<&Run> = runs.filter(|run| run.status != "rolled_back").collect();
    runs.sort_by_key(|run| run.ordinal);
    if runs.last().is_some_and(|run| {
        run.fresh
            && !run.started
            && matches!(run.status.as_str(), "preparing" | "queued" | "starting")
            && !side(run)
    }) {
        return None;
    }
    let from = &runs
        .iter()
        .rfind(|run| run.started || (run.status == "starting" && run.handed_off))?
        .selection;
    let account = |id: &str| providers.iter().find(|p| p.instance == id);
    let (source, target) = (account(&from.instance), account(&next.instance));
    let shares = source.zip(target).is_some_and(|(source, target)| {
        source.continuation.is_some()
            && source.continuation == target.continuation
            && source.driver == target.driver
    });
    (from.instance != next.instance && !shares).then(|| Handoff {
        from: vec![from.into()],
        to: next.into(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn providers() -> Vec<Provider> {
        crate::environment_settings::Info::decode(&json!({"providers":[
            {"instanceId":"claude","driver":"claudeAgent","continuation":{"groupKey":"home"},"models":[
                {"slug":"opus","name":"Claude Opus 5","capabilities":{"optionDescriptors":[
                    {"id":"effort","type":"select","options":[
                        {"id":"low","label":"Low"},{"id":"high","label":"High","isDefault":true}]}]}},
                {"slug":"haiku","name":"Claude Haiku 5"}]},
            {"instanceId":"work","driver":"claudeAgent","continuation":{"groupKey":"home"}},
            {"instanceId":"codex","driver":"codex","models":[{"slug":"gpt","name":"GPT-5"}]}
        ]}))
        .providers
    }

    fn pick(instance: &str, model: &str, effort: Option<&str>) -> Selection {
        Selection {
            instance: instance.into(),
            model: model.into(),
            options: effort
                .map(|e| ("effort".into(), e.into()))
                .into_iter()
                .collect(),
        }
    }

    #[test]
    fn an_agent_names_its_model_and_the_effort_asked_for() {
        let all = providers();
        let named = |instance: &str, reported: Option<&str>, asked: Option<&Selection>| {
            agent_model(&all, instance, reported, asked)
                .map(|(name, effort)| (name, effort.unwrap_or_default()))
        };
        let row = |name: &str, effort: &str| Some((name.to_owned(), effort.to_owned()));
        let asked = pick("claude", "opus", Some("low"));
        assert_eq!(named("claude", None, Some(&asked)), row("Opus 5", "Low"));
        assert_eq!(
            named("claude", Some("haiku"), Some(&asked)),
            row("Haiku 5", "")
        );
        let own = pick("claude", "claude-opus-4-6[1m]", Some("max"));
        assert_eq!(
            named("claude", None, Some(&own)),
            row("Claude Opus 4.6[1m]", "max")
        );
        assert_eq!(
            named("gone", Some("gpt-5.4-mini"), None),
            row("GPT-5.4-Mini", "")
        );
        assert_eq!(
            named("gone", Some("openai/claude-sonnet-4-20250514"), None),
            row("openai/Claude Sonnet 4 20250514", "")
        );
        assert_eq!(named("claude", None, None), None);
    }

    #[test]
    fn a_switch_names_only_what_changed() {
        let all = providers();
        let label = |from, to| switched(&all, &from, &to);
        let opus = |effort| pick("claude", "opus", effort);
        assert_eq!(
            label(opus(None), pick("claude", "haiku", None)).as_deref(),
            Some("Opus 5 → Haiku 5")
        );
        // An unset effort is the model's default.
        assert_eq!(label(opus(None), opus(Some("high"))), None);
        assert_eq!(
            label(opus(None), opus(Some("low"))).as_deref(),
            Some("High → Low")
        );
        assert_eq!(model_name(&all, "codex", "gpt"), "GPT-5");
    }

    #[test]
    fn a_handoff_is_pending_until_the_session_can_continue() {
        let all = providers();
        let run = |id: &str, instance: &str| Run {
            id: id.into(),
            status: "completed".into(),
            started: true,
            instance: instance.into(),
            selection: pick(instance, "opus", None),
            ..Default::default()
        };
        let runs = [run("a", "claude")];
        let next = |instance| {
            pending_handoff(&all, runs.iter(), |_| false, &pick(instance, "x", None)).is_some()
        };
        assert!(next("codex"));
        assert!(!next("claude"));
        assert!(!next("work"), "the accounts share their sessions");
        let mut fresh = Run {
            ordinal: 2,
            status: "queued".into(),
            fresh: true,
            started: false,
            ..run("b", "claude")
        };
        let both = |fresh: &Run, side| {
            let runs = [run("a", "claude"), fresh.clone()];
            pending_handoff(&all, runs.iter(), |_| side, &pick("codex", "x", None)).is_some()
        };
        assert!(!both(&fresh, false));
        assert!(both(&fresh, true), "a scheduled run is a side conversation");
        fresh.status = "cancelled".into();
        assert!(both(&fresh, false));
    }
}
