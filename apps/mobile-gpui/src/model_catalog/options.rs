//! The controls a model offers besides its name, such as reasoning effort.

use serde_json::{Value, json};

const DEFAULT_VARIANT: &str = "t3:default";
const REASONING: [&str; 8] = [
    "reasoningEffort",
    "effort",
    "reasoning",
    "variant",
    "reasoning_effort",
    "thinking_level",
    "thought_level",
    "thinking",
];

#[derive(Clone, Debug, PartialEq)]
pub struct Descriptor {
    pub id: String,
    pub label: String,
    pub control: Control,
    reasoning: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Control {
    Select {
        choices: Vec<Choice>,
        /// Levels that only typing the word in the prompt selects.
        injected: Vec<String>,
        current: Option<String>,
    },
    Toggle(Option<bool>),
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub id: String,
    pub label: String,
    pub description: Option<String>,
    default: bool,
}

pub fn decode(value: &Value) -> Vec<Descriptor> {
    super::list(value)
        .filter_map(|entry| {
            let id = super::text(&entry["id"])?;
            let control = match entry["type"].as_str()? {
                "boolean" => Control::Toggle(entry["currentValue"].as_bool()),
                "select" => Control::Select {
                    choices: super::list(&entry["options"])
                        .filter_map(|choice| {
                            let id = super::text(&choice["id"])?;
                            Some(Choice {
                                label: super::text(&choice["label"]).unwrap_or_else(|| id.clone()),
                                description: super::text(&choice["description"]),
                                default: choice["isDefault"] == true,
                                id,
                            })
                        })
                        .collect(),
                    injected: super::strings(&entry["promptInjectedValues"]),
                    current: super::text(&entry["currentValue"]),
                },
                _ => return None,
            };
            Some(Descriptor {
                label: super::text(&entry["label"]).unwrap_or_else(|| id.clone()),
                reasoning: entry["role"] == "reasoning" || REASONING.contains(&id.as_str()),
                id,
                control,
            })
        })
        .collect()
}

fn default_choice(choices: &[Choice]) -> Option<&str> {
    choices
        .iter()
        .find(|choice| choice.default)
        .map(|choice| choice.id.as_str())
}

impl Descriptor {
    pub fn current(&self) -> Option<Value> {
        match &self.control {
            Control::Toggle(on) => on.map(Value::from),
            Control::Select {
                choices, current, ..
            } => current
                .as_deref()
                .or_else(|| default_choice(choices))
                .map(Value::from),
        }
    }

    /// What the thread really runs with: no variant is sent unless one was chosen.
    pub fn shown(&self, chosen: &[Value]) -> Option<String> {
        let Control::Select { choices, .. } = &self.control else {
            return None;
        };
        if self.id == "variant" && !chosen.iter().any(|option| option["id"] == "variant") {
            return choices
                .iter()
                .any(|choice| choice.id == DEFAULT_VARIANT)
                .then(|| DEFAULT_VARIANT.to_owned());
        }
        self.current()?.as_str().map(str::to_owned)
    }

    pub fn shown_label(&self, chosen: &[Value]) -> Option<&str> {
        let Control::Select { choices, .. } = &self.control else {
            return None;
        };
        let shown = self.shown(chosen);
        choices
            .iter()
            .find(|choice| shown.as_ref() == Some(&choice.id))
            .map(|choice| choice.label.as_str())
            .or_else(|| (self.id == "variant").then_some("Unknown"))
    }

    fn set(&mut self, value: &Value) {
        match &mut self.control {
            Control::Toggle(on) => {
                if let Some(value) = value.as_bool() {
                    *on = Some(value);
                }
            }
            Control::Select {
                choices,
                injected,
                current,
            } => {
                let Some(value) = super::text(value) else {
                    return;
                };
                let listed = choices.iter().any(|choice| choice.id == value);
                if listed && injected.contains(&value) {
                    *current = default_choice(choices).map(str::to_owned);
                } else if listed || choices.is_empty() {
                    *current = Some(value);
                }
            }
        }
    }
}

fn chosen(options: &[Value], id: &str) -> Option<Value> {
    options
        .iter()
        .find(|option| option["id"] == id)
        .map(|option| option["value"].clone())
}

fn has_toggle(descriptors: &[Descriptor], id: &str) -> bool {
    descriptors
        .iter()
        .any(|entry| entry.id == id && matches!(entry.control, Control::Toggle(_)))
}

/// Ultracode used to be an effort level and is now a switch of its own.
fn upgrade(descriptors: &[Descriptor], options: &[Value]) -> Vec<Value> {
    let mut options = options.to_vec();
    if has_toggle(descriptors, "ultracode")
        && chosen(&options, "effort") == Some(json!("ultracode"))
    {
        for option in &mut options {
            if option["id"] == "effort" {
                option["value"] = json!("xhigh");
            }
        }
        if chosen(&options, "ultracode").is_none() {
            options.push(json!({"id":"ultracode","value":true}));
        }
    }
    options
}

/// The controls with the thread's own choices applied. Fast mode is off unless chosen.
pub fn resolve(descriptors: &[Descriptor], options: &[Value]) -> Vec<Descriptor> {
    let mut options = upgrade(descriptors, options);
    if has_toggle(descriptors, "fastMode") && chosen(&options, "fastMode").is_none() {
        options.push(json!({"id":"fastMode","value":false}));
    }
    let mut resolved = descriptors.to_vec();
    for descriptor in &mut resolved {
        if let Some(value) = chosen(&options, &descriptor.id) {
            descriptor.set(&value);
        }
    }
    resolved
}

fn wire(descriptors: &[Descriptor]) -> Vec<Value> {
    descriptors
        .iter()
        .filter_map(|entry| Some(json!({"id":entry.id,"value":entry.current()?})))
        .collect()
}

/// The choices already made, with values the model no longer knows put right.
pub fn explicit(descriptors: &[Descriptor], options: &[Value]) -> Vec<Value> {
    let options = upgrade(descriptors, options);
    wire(&resolve(descriptors, &options))
        .into_iter()
        .filter(|entry| options.iter().any(|option| option["id"] == entry["id"]))
        .collect()
}

/// Every choice after one of `resolved` changes, as the thread stores them.
pub fn change(resolved: &[Descriptor], id: &str, value: &Value) -> Vec<Value> {
    let mut resolved = resolved.to_vec();
    if let Some(descriptor) = resolved.iter_mut().find(|entry| entry.id == id) {
        descriptor.set(value);
    }
    wire(&resolved)
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

fn has_ultrathink(prompt: &str) -> bool {
    let prompt = prompt.to_ascii_lowercase();
    prompt.match_indices("ultrathink").any(|(at, word)| {
        !prompt[..at].ends_with(is_word) && !prompt[at + word.len()..].starts_with(is_word)
    })
}

/// The prompt without the prefix that asks for the deepest reasoning.
pub fn without_prefix(prompt: &str) -> &str {
    const PREFIX: &str = "Ultrathink:";
    prompt
        .get(..PREFIX.len())
        .filter(|start| start.eq_ignore_ascii_case(PREFIX))
        .map_or(prompt, |_| prompt[PREFIX.len()..].trim_start())
}

/// How the words of the prompt decide the model's first choice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PromptControl {
    pub active: bool,
    /// The word stands in the text itself, so no choice can replace it.
    pub in_body: bool,
}

pub fn prompt_control(descriptors: &[Descriptor], prompt: &str) -> PromptControl {
    let active = primary(descriptors).is_some_and(
        |entry| matches!(&entry.control, Control::Select { injected, .. } if !injected.is_empty()),
    ) && has_ultrathink(prompt);
    PromptControl {
        active,
        in_body: active && has_ultrathink(without_prefix(prompt)),
    }
}

pub fn primary(descriptors: &[Descriptor]) -> Option<&Descriptor> {
    descriptors
        .iter()
        .find(|entry| matches!(entry.control, Control::Select { .. }))
}

/// One line for the composer chip, such as `High Fast · Ultracode`.
pub fn summary(
    resolved: &[Descriptor],
    options: &[Value],
    control: PromptControl,
    on: &str,
    off: &str,
    normal: &str,
) -> String {
    let first = primary(resolved).map(|entry| entry.id.as_str());
    let mut labels: Vec<String> = Vec::new();
    let mut fallback = None;
    let mut speed = None;
    let mut reasoning = None;
    for entry in resolved {
        let label = match &entry.control {
            Control::Toggle(value) if entry.id == "fastMode" => {
                speed = (*value == Some(true)).then_some("Fast");
                fallback = Some(speed.unwrap_or(normal).to_owned());
                continue;
            }
            Control::Toggle(value) if entry.id == "ultracode" => {
                if *value == Some(true) {
                    labels.push(entry.label.clone());
                }
                continue;
            }
            Control::Toggle(value) => {
                let text = if *value == Some(true) { on } else { off };
                Some(text.replace("{label}", &entry.label))
            }
            Control::Select { choices, .. } => {
                if entry.id == "serviceTier" {
                    let value = entry.current();
                    let value = value.as_ref().and_then(Value::as_str);
                    let tier = |label: &str| choices.iter().find(|choice| choice.label == label);
                    let tiers = [tier("Ultrafast"), tier("Fast")];
                    let chosen = tiers
                        .into_iter()
                        .flatten()
                        .find(|tier| value == Some(tier.id.as_str()));
                    if chosen.is_some()
                        || (value == Some("default") && tiers.iter().any(Option::is_some))
                    {
                        speed = chosen.map(|tier| tier.label.as_str());
                        fallback = Some(
                            choices
                                .iter()
                                .find(|choice| value == Some(choice.id.as_str()))
                                .map_or(normal, |choice| &choice.label)
                                .to_owned(),
                        );
                        continue;
                    }
                }
                if control.active && first == Some(entry.id.as_str()) {
                    Some("Ultrathink".to_owned())
                } else {
                    entry
                        .shown_label(options)
                        .or_else(|| (entry.id == "thinking").then_some(entry.label.as_str()))
                        .map(str::to_owned)
                }
            }
        };
        if let Some(label) = label {
            if entry.reasoning && matches!(entry.control, Control::Select { .. }) {
                reasoning.get_or_insert(labels.len());
            }
            labels.push(label);
        }
    }
    if labels.is_empty()
        && let Some(fallback) = fallback
    {
        return fallback;
    }
    if let Some(speed) = speed {
        match reasoning.and_then(|index| labels.get_mut(index)) {
            Some(label) => *label = format!("{label} {speed}"),
            None => labels.push(speed.to_owned()),
        }
    }
    labels.join(" · ")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn claude() -> Vec<Descriptor> {
        decode(&json!([
            {"id":"effort","label":"Reasoning","type":"select","currentValue":"high",
             "promptInjectedValues":["ultrathink"],
             "options":[{"id":"low","label":"Low"},{"id":"high","label":"High","isDefault":true},
                        {"id":"xhigh","label":"Extra High"},{"id":"ultrathink","label":"Ultrathink"}]},
            {"id":"ultracode","label":"Ultracode","type":"boolean","currentValue":false},
            {"id":"fastMode","label":"Fast mode","type":"boolean"}
        ]))
    }

    fn line(options: &[Value], prompt: &str) -> String {
        let resolved = resolve(&claude(), options);
        let control = prompt_control(&resolved, prompt);
        summary(
            &resolved,
            options,
            control,
            "{label} On",
            "{label} Off",
            "Normal",
        )
    }

    #[test]
    fn stored_choices_survive_a_model_that_renamed_or_dropped_them() {
        let old = [
            json!({"id":"effort","value":"ultracode"}),
            json!({"id":"gone","value":1}),
        ];
        assert_eq!(
            explicit(&claude(), &old),
            [
                json!({"id":"effort","value":"xhigh"}),
                json!({"id":"ultracode","value":true})
            ]
        );
        assert_eq!(line(&old, ""), "Extra High · Ultracode");
        let injected = [json!({"id":"effort","value":"ultrathink"})];
        assert_eq!(
            explicit(&claude(), &injected),
            [json!({"id":"effort","value":"high"})]
        );
    }

    #[test]
    fn speed_joins_the_reasoning_level() {
        assert_eq!(line(&[], ""), "High");
        assert_eq!(
            line(&[json!({"id":"fastMode","value":true})], ""),
            "High Fast"
        );
        assert_eq!(
            change(&resolve(&claude(), &[]), "effort", &json!("low")),
            [
                json!({"id":"effort","value":"low"}),
                json!({"id":"ultracode","value":false}),
                json!({"id":"fastMode","value":false})
            ]
        );
    }

    #[test]
    fn the_prompt_takes_over_reasoning_only_as_a_whole_word() {
        let control = |prompt| prompt_control(&claude(), prompt);
        assert_eq!(control("ultrathinking é"), PromptControl::default());
        assert!(control("Ultrathink: go").active && !control("Ultrathink: go").in_body);
        assert!(control("please ULTRATHINK").in_body);
        assert_eq!(without_prefix("ultrathink:  go"), "go");
        assert_eq!(line(&[], "ultrathink: go"), "Ultrathink");
    }
}
