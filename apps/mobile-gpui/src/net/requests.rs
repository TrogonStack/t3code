use super::uploads;
use serde_json::{Map, Value, json};
use std::{collections::HashMap, ops::Range};

#[derive(Debug, Default, PartialEq)]
pub struct Requests {
    pub approvals: Vec<Approval>,
    pub inputs: Vec<UserInput>,
    /// A secret, link, feedback or handoff card this client has no screen for.
    pub elsewhere: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Approval {
    pub id: String,
    pub title: String,
    pub detail: Option<String>,
    pub reason: Option<String>,
    pub full_access: Option<FullAccess>,
    pub hooks: Option<Hooks>,
    pub choices: Option<Vec<Choice>>,
    pub live: bool,
    pub feedback: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FullAccess {
    AskRule,
    ProviderCheck,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Hooks {
    pub branch: String,
    pub files: Vec<String>,
    pub commands: Vec<(String, String)>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Choice {
    pub decision: String,
    pub label: String,
    pub warning: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct UserInput {
    pub id: String,
    pub questions: Vec<Question>,
    pub answerable: bool,
    pub dismissible: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Question {
    pub id: String,
    pub header: String,
    pub text: String,
    pub choices: Vec<QuestionChoice>,
    pub multiple: bool,
    pub minimum: Option<usize>,
    pub custom: bool,
    pub initial: Option<String>,
    pub required: Option<bool>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct QuestionChoice {
    pub value: String,
    pub label: String,
    pub description: Option<String>,
    pub preview: Option<String>,
}

#[derive(Clone, Default)]
pub struct Draft {
    pub selected: Vec<String>,
    pub custom: Option<String>,
    pub files: uploads::Files,
}

#[derive(Clone)]
pub enum Answer {
    Decide {
        decision: String,
        feedback: Option<String>,
    },
    Submit(Submission),
    Dismiss,
}

#[derive(Clone, Default)]
pub struct Submission {
    pub answers: Value,
    /// Files by question, uploaded before the answer is sent.
    pub files: Vec<(String, uploads::Files)>,
    pub uploaded: Vec<Value>,
}

impl Submission {
    pub(super) fn all_files(&self) -> uploads::Files {
        self.files
            .iter()
            .flat_map(|(_, files)| files.iter().cloned())
            .collect()
    }

    fn body(self) -> Option<Value> {
        let mut body = json!({"type":"runtime-request.respond","answers":self.answers});
        let mut uploaded = self.uploaded.into_iter();
        let mut attached = Map::new();
        for (question, files) in self
            .files
            .into_iter()
            .filter(|(_, files)| !files.is_empty())
        {
            let sent: Vec<_> = uploaded.by_ref().take(files.len()).collect();
            if sent.len() != files.len() {
                return None;
            }
            attached.insert(question, Value::Array(sent));
        }
        if !attached.is_empty() {
            body["attachmentsByQuestionId"] = Value::Object(attached);
        }
        Some(body)
    }
}

fn text(v: &Value, key: &str) -> Option<String> {
    v[key].as_str().filter(|s| !s.is_empty()).map(String::from)
}

fn list(v: &Value) -> impl Iterator<Item = &Value> {
    v.as_array().into_iter().flatten()
}

impl Requests {
    pub(super) fn read<'a>(
        pending: impl Iterator<Item = &'a Value>,
        items: &HashMap<String, Value>,
        elsewhere: bool,
    ) -> Self {
        let mut requests = Self {
            elsewhere,
            ..Self::default()
        };
        for request in pending {
            let (Some(id), Some(kind)) = (request["id"].as_str(), request["kind"].as_str()) else {
                continue;
            };
            let capability = request["responseCapability"]["type"].as_str();
            let item = items.get(id);
            match kind {
                "user_input" => {
                    let Some(item) = item.filter(|item| item["type"] == "user_input_request")
                    else {
                        continue;
                    };
                    requests.inputs.push(UserInput {
                        id: id.into(),
                        questions: list(&item["questions"])
                            .filter_map(Question::read)
                            .collect(),
                        answerable: matches!(capability, Some("live" | "message")),
                        dismissible: item["responseMode"] == "message"
                            || capability == Some("message"),
                    });
                }
                "auth_refresh" | "dynamic_tool_call" => {}
                _ => {
                    let live = capability == Some("live");
                    let item = item
                        .filter(|item| item["type"] == "approval_request")
                        .unwrap_or(&Value::Null);
                    requests.approvals.push(Approval {
                        id: id.into(),
                        title: text(item, "appName").unwrap_or_else(|| kind.into()),
                        detail: text(item, "prompt"),
                        reason: text(item, "reason"),
                        full_access: match item["fullAccessOverride"].as_str() {
                            Some("ask_rule") => Some(FullAccess::AskRule),
                            Some("provider_check") => Some(FullAccess::ProviderCheck),
                            _ => None,
                        },
                        hooks: item["pushHooks"]["branch"].as_str().map(|branch| Hooks {
                            branch: branch.into(),
                            files: list(&item["pushHooks"]["files"])
                                .filter_map(|file| file.as_str().map(String::from))
                                .collect(),
                            commands: list(&item["pushHooks"]["commands"])
                                .filter_map(|c| text(c, "name").zip(text(c, "command")))
                                .collect(),
                        }),
                        choices: item["options"].as_array().map(|options| {
                            options
                                .iter()
                                .filter_map(|option| {
                                    Some(Choice {
                                        decision: text(option, "decision")?,
                                        label: text(option, "label")?,
                                        warning: text(option, "warning"),
                                    })
                                })
                                .collect()
                        }),
                        live,
                        feedback: live && request["responseCapability"]["supportsFeedback"] == true,
                    });
                }
            }
        }
        requests
    }

    fn accepts(&self, id: &str, answer: &Answer) -> bool {
        match answer {
            Answer::Decide { decision, feedback } => self.approvals.iter().any(|request| {
                request.id == id
                    && request.live
                    && (feedback.is_none() || (request.feedback && decision == "decline"))
            }),
            Answer::Submit(_) => self
                .inputs
                .iter()
                .any(|request| request.id == id && request.answerable),
            Answer::Dismiss => self
                .inputs
                .iter()
                .any(|request| request.id == id && request.dismissible),
        }
    }

    pub(super) fn command(&self, id: &str, answer: Answer) -> Option<Value> {
        if !self.accepts(id, &answer) {
            return None;
        }
        let mut body = match answer {
            Answer::Decide { decision, feedback } => {
                let mut body = json!({"type":"runtime-request.respond","decision":decision});
                if let Some(feedback) = feedback {
                    body["feedback"] = json!(feedback);
                }
                body
            }
            Answer::Submit(submission) => submission.body()?,
            Answer::Dismiss => json!({"type":"thread.user-input.dismiss"}),
        };
        body["requestId"] = json!(id);
        Some(body)
    }
}

impl Question {
    fn read(v: &Value) -> Option<Self> {
        Some(Self {
            id: v["id"].as_str()?.into(),
            header: v["header"].as_str().unwrap_or_default().into(),
            text: v["question"].as_str().unwrap_or_default().into(),
            choices: list(&v["options"])
                .filter_map(|option| {
                    let label = option["label"].as_str()?;
                    Some(QuestionChoice {
                        value: option["value"]
                            .as_str()
                            .unwrap_or_else(|| label.trim())
                            .into(),
                        label: label.into(),
                        description: text(option, "description").filter(|s| s != label),
                        preview: text(option, "preview"),
                    })
                })
                .collect(),
            multiple: v["multiSelect"] == true,
            minimum: v["minSelections"].as_u64().map(|n| n as usize),
            custom: v["allowCustomAnswer"] != false,
            initial: v["initialAnswer"].as_str().map(String::from),
            required: v["required"].as_bool(),
        })
    }

    pub fn seed(&self) -> Draft {
        Draft {
            custom: self.initial.clone().filter(|_| self.custom),
            ..Draft::default()
        }
    }

    pub fn selected(&self, draft: &Draft, value: &str) -> bool {
        let typed = self.custom && draft.custom.as_ref().is_some_and(|s| !s.trim().is_empty());
        !typed && draft.selected.iter().any(|s| s == value)
    }

    pub fn toggle(&self, draft: &mut Draft, value: &str) {
        draft.custom = Some(String::new());
        if !self.multiple {
            draft.selected = vec![value.into()];
        } else if let Some(i) = draft.selected.iter().position(|s| s == value) {
            draft.selected.remove(i);
        } else {
            draft.selected.push(value.into());
        }
    }

    pub fn write(&self, draft: &mut Draft, custom: String) {
        if self.initial.is_some() || !custom.trim().is_empty() {
            draft.selected.clear();
        }
        draft.custom = Some(custom);
    }

    fn answer(&self, draft: &Draft) -> Option<Value> {
        // Typed text cannot stand in for a required minimum of checked options.
        let counted = self.multiple && self.required == Some(true) && self.minimum.is_some();
        let custom = draft.custom.as_deref().filter(|_| self.custom);
        let custom = if self.initial.is_some() {
            custom
        } else {
            custom.map(str::trim).filter(|s| !s.is_empty())
        };
        if let Some(custom) = custom.filter(|s| !s.is_empty() && !counted) {
            return Some(json!(custom));
        }
        if self.required == Some(false) && self.choices.is_empty() {
            return Some(json!(""));
        }
        let custom = custom.or((self.custom && !draft.files.is_empty()).then_some(""));
        if !self.multiple {
            return draft
                .selected
                .first()
                .map(String::as_str)
                .or(custom)
                .map(|s| json!(s));
        }
        if draft.selected.is_empty() {
            return match custom {
                _ if counted => None,
                Some(custom) => Some(json!(custom)),
                None => (self.required != Some(true)).then(|| json!([])),
            };
        }
        (draft.selected.len() >= self.minimum.unwrap_or(1)).then(|| json!(draft.selected))
    }
}

impl UserInput {
    pub fn answers(&self, drafts: &HashMap<String, Draft>) -> Option<Value> {
        let empty = Draft::default();
        let mut answers = Map::new();
        for question in &self.questions {
            match question.answer(drafts.get(&question.id).unwrap_or(&empty)) {
                Some(answer) => {
                    answers.insert(question.id.clone(), answer);
                }
                None if question.required == Some(false) => {}
                None => return None,
            }
        }
        Some(Value::Object(answers))
    }

    pub fn submission(&self, drafts: &HashMap<String, Draft>) -> Option<Submission> {
        Some(Submission {
            answers: self.answers(drafts)?,
            files: self
                .questions
                .iter()
                .filter(|question| question.custom)
                .filter_map(|question| {
                    let files = &drafts.get(&question.id)?.files;
                    (!files.is_empty()).then(|| (question.id.clone(), files.clone()))
                })
                .collect(),
            uploaded: vec![],
        })
    }
}

const SHOWN: usize = 100_000;
const ENDING: usize = 4_000;

/// Text to approve, with every character a screen would not draw spelled out in `named`.
#[derive(Debug, Default, PartialEq)]
pub struct Visible {
    pub text: String,
    pub named: Vec<Range<usize>>,
}

fn undrawn(c: char) -> bool {
    match c {
        '\n' | '\t' => false,
        c if c.is_control() => true,
        _ => matches!(c as u32,
            0xAD | 0x34F | 0x600..=0x605 | 0x61C | 0x6DD | 0x70F | 0x890..=0x891 | 0x8E2
            | 0x115F..=0x1160 | 0x17B4..=0x17B5 | 0x180B..=0x180F | 0x200B..=0x200F
            | 0x2028..=0x202E | 0x2060..=0x206F | 0x3164 | 0xFE00..=0xFE0F | 0xFEFF | 0xFFA0
            | 0xFFF0..=0xFFFB | 0x110BD | 0x110CD | 0x13430..=0x1343F | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A | 0xE0000..=0xE0FFF),
    }
}

fn picture(c: char) -> bool {
    matches!(c as u32,
        0xA9 | 0xAE | 0x203C | 0x2049 | 0x2122 | 0x2139 | 0x2194..=0x21AA | 0x231A..=0x23FA
        | 0x25AA..=0x25FE | 0x2600..=0x27BF | 0x2934..=0x2935 | 0x2B05..=0x2B55 | 0x3030 | 0x303D
        | 0x3297 | 0x3299 | 0x1F000..=0x1F3FA | 0x1F400..=0x1FAFF)
}

fn visible(source: &str) -> Visible {
    let mut out = Visible::default();
    let mut before = ['\0'; 2];
    let mut chars = source.chars().peekable();
    while let Some(c) = chars.next() {
        let next = chars.peek().copied().unwrap_or('\0');
        let part_of_emoji = match c {
            '\u{FE0E}' => picture(before[1]),
            '\u{FE0F}' => {
                picture(before[1])
                    || (matches!(before[1], '0'..='9' | '#' | '*') && next == '\u{20E3}')
            }
            '\u{200D}' => {
                picture(next)
                    && (picture(before[1])
                        || (matches!(before[1], '\u{FE0F}' | '\u{1F3FB}'..='\u{1F3FF}')
                            && picture(before[0])))
            }
            _ => false,
        };
        before = [before[1], c];
        if part_of_emoji || !undrawn(c) {
            out.text.push(c);
            continue;
        }
        let start = out.text.len();
        match c {
            '\r' => out.text.push_str("\\r"),
            '\u{8}' => out.text.push_str("\\b"),
            '\u{1b}' => out.text.push_str("\\e"),
            _ => out.text.push_str(&format!("U+{:04X}", c as u32)),
        }
        match out.named.last_mut() {
            Some(run) if run.end == start => run.end = out.text.len(),
            _ => out.named.push(start..out.text.len()),
        }
    }
    out
}

/// The text, or its beginning, hidden length and end when it is too long to lay out.
pub fn approval_text(source: &str) -> (Visible, Option<(usize, Visible)>) {
    let length = source.chars().count();
    if length <= SHOWN {
        return (visible(source), None);
    }
    let at = |n: usize| {
        source
            .char_indices()
            .nth(n)
            .map_or(source.len(), |(i, _)| i)
    };
    (
        visible(&source[..at(SHOWN - ENDING)]),
        Some((length - SHOWN, visible(&source[at(length - ENDING)..]))),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn question(v: Value) -> UserInput {
        UserInput {
            id: "r".into(),
            questions: vec![Question::read(&v).unwrap()],
            answerable: true,
            dismissible: false,
        }
    }

    fn answer(input: &UserInput, draft: Draft) -> Option<Value> {
        input.answers(&HashMap::from([("q".into(), draft)]))
    }

    #[test]
    fn answers_follow_the_question_rules_shared_with_the_other_clients() {
        let options = json!([{"label":" One ","description":"x"},{"label":"Two","value":" two "}]);
        let single = question(json!({"id":"q","options":options}));
        let q = &single.questions[0];
        let mut draft = q.seed();
        assert_eq!(answer(&single, draft.clone()), None);
        q.toggle(&mut draft, "One");
        q.toggle(&mut draft, " two ");
        assert_eq!(answer(&single, draft.clone()), Some(json!({"q":" two "})));
        q.write(&mut draft, " other ".into());
        assert!(!q.selected(&draft, " two "));
        assert_eq!(answer(&single, draft), Some(json!({"q":"other"})));

        let multiple = question(json!({"id":"q","options":options,"multiSelect":true}));
        let q = &multiple.questions[0];
        let mut draft = q.seed();
        assert_eq!(answer(&multiple, draft.clone()), Some(json!({"q":[]})));
        q.toggle(&mut draft, "One");
        q.toggle(&mut draft, " two ");
        assert_eq!(answer(&multiple, draft), Some(json!({"q":["One"," two "]})));

        let counted = question(
            json!({"id":"q","options":options,"multiSelect":true,"required":true,"minSelections":2}),
        );
        let q = &counted.questions[0];
        let mut draft = q.seed();
        q.write(&mut draft, "text".into());
        assert_eq!(answer(&counted, draft.clone()), None);
        q.toggle(&mut draft, "One");
        assert_eq!(answer(&counted, draft), None);

        let optional = question(json!({"id":"q","options":options,"required":false}));
        assert_eq!(answer(&optional, Draft::default()), Some(json!({})));
        let prefilled = question(json!({"id":"q","options":[],"initialAnswer":" kept "}));
        let draft = prefilled.questions[0].seed();
        assert_eq!(answer(&prefilled, draft), Some(json!({"q":" kept "})));
    }

    #[test]
    fn files_answer_a_question_and_travel_beside_the_answers() {
        let file = |name: &str| {
            std::sync::Arc::new(uploads::Picked {
                reference: None,
                name: name.into(),
                mime: "image/png".into(),
                path: Default::default(),
                size: 1,
                is_pasted_text: false,
            })
        };
        let input = question(json!({"id":"q","options":[{"label":"One"}]}));
        let draft = Draft {
            files: vec![file("a.png"), file("b.png")],
            ..Draft::default()
        };
        let mut sent = input
            .submission(&HashMap::from([("q".into(), draft)]))
            .unwrap();
        assert_eq!(sent.answers, json!({"q":""}));
        assert_eq!(sent.all_files().len(), 2);
        assert!(sent.clone().body().is_none());
        sent.uploaded = vec![json!({"id":"1"}), json!({"id":"2"})];
        assert_eq!(
            sent.body().unwrap()["attachmentsByQuestionId"],
            json!({"q":[{"id":"1"},{"id":"2"}]})
        );
    }

    #[test]
    fn approval_text_spells_out_what_a_screen_hides() {
        let (shown, cut) = approval_text("rm a\u{202E}\u{200B}b\r\n1\u{FE0F}\u{20E3}👩🏽\u{200D}💻");
        assert_eq!(
            shown.text,
            "rm aU+202EU+200Bb\\r\n1\u{FE0F}\u{20E3}👩🏽\u{200D}💻"
        );
        assert_eq!(shown.named.len(), 2);
        assert!(cut.is_none());
        let (_, cut) = approval_text(&format!("{}; rm -rf /", "a".repeat(SHOWN)));
        let (hidden, end) = cut.unwrap();
        assert_eq!(hidden, 10);
        assert!(end.text.ends_with("; rm -rf /"));
    }
}
