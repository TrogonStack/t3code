//! The sidebar's configurable thread-row layout (`threadRowLayout.ts`). The stored shape is the
//! client's `sidebarRowLayout` map: item ids per line, with `:form` where an item has more than
//! one look. Ids are a persistence contract and must not be renamed.

use serde_json::{Map, Value, json};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Line {
    Top,
    Middle,
    Bottom,
    Hidden,
}

impl Line {
    pub const ALL: [Self; 4] = [Self::Top, Self::Middle, Self::Bottom, Self::Hidden];
    pub const VISIBLE: [Self; 3] = [Self::Top, Self::Middle, Self::Bottom];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Top => "top",
            Self::Middle => "middle",
            Self::Bottom => "bottom",
            Self::Hidden => "hidden",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Middle => "Middle",
            Self::Bottom => "Bottom",
            Self::Hidden => "Hidden",
        }
    }

    pub fn previous(self) -> Option<Self> {
        match self {
            Self::Top => None,
            Self::Middle => Some(Self::Top),
            Self::Bottom => Some(Self::Middle),
            Self::Hidden => Some(Self::Bottom),
        }
    }

    pub fn next(self) -> Option<Self> {
        match self {
            Self::Top => Some(Self::Middle),
            Self::Middle => Some(Self::Bottom),
            Self::Bottom => Some(Self::Hidden),
            Self::Hidden => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ItemId {
    Title,
    ProjectIcon,
    ProjectName,
    Environment,
    Branch,
    Terminals,
    PullRequest,
    Issues,
    Agents,
    Subagents,
    Time,
    Spacer,
}

impl ItemId {
    pub const ALL: [Self; 12] = [
        Self::Title,
        Self::ProjectIcon,
        Self::ProjectName,
        Self::Environment,
        Self::Branch,
        Self::Terminals,
        Self::PullRequest,
        Self::Issues,
        Self::Agents,
        Self::Subagents,
        Self::Time,
        Self::Spacer,
    ];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Title => "title",
            Self::ProjectIcon => "projectIcon",
            Self::ProjectName => "projectName",
            Self::Environment => "environment",
            Self::Branch => "branch",
            Self::Terminals => "terminals",
            Self::PullRequest => "pullRequest",
            Self::Issues => "issues",
            Self::Agents => "agents",
            Self::Subagents => "subagents",
            Self::Time => "time",
            Self::Spacer => "spacer",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Title => "Thread title",
            Self::ProjectIcon => "Project icon",
            Self::ProjectName => "Project name",
            Self::Environment => "Environment",
            Self::Branch => "Branch and worktree",
            Self::Terminals => "Running terminals",
            Self::PullRequest => "Pull request",
            Self::Issues => "Linked issues",
            Self::Agents => "Provider",
            Self::Subagents => "Running subagents",
            Self::Time => "Time and status",
            Self::Spacer => "Spacer",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|id| id.wire() == value)
    }

    pub fn forms(self) -> &'static [Form] {
        match self {
            Self::Environment | Self::Branch => &[Form::Wide, Form::Compact],
            Self::Title => &[Form::Truncate, Form::Wrap],
            _ => &[],
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Form {
    Wide,
    Compact,
    Truncate,
    Wrap,
}

impl Form {
    pub fn wire(self) -> &'static str {
        match self {
            Self::Wide => "wide",
            Self::Compact => "compact",
            Self::Truncate => "truncate",
            Self::Wrap => "wrap",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Wide => "Icon and name",
            Self::Compact => "Icon only",
            Self::Truncate => "One line",
            Self::Wrap => "Wrap to two lines",
        }
    }

    fn from_wire(value: &str) -> Option<Self> {
        match value {
            "wide" => Some(Self::Wide),
            "compact" => Some(Self::Compact),
            "truncate" => Some(Self::Truncate),
            "wrap" => Some(Self::Wrap),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Token {
    pub id: ItemId,
    pub form: Option<Form>,
    /// Unique within a layout, so repeated spacers can be addressed while editing.
    pub key: String,
}

impl Token {
    fn stored(&self) -> String {
        match self.form {
            Some(form) => format!("{}:{}", self.id.wire(), form.wire()),
            None => self.id.wire().to_owned(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Layout {
    pub top: Vec<Token>,
    pub middle: Vec<Token>,
    pub bottom: Vec<Token>,
    pub hidden: Vec<Token>,
    pub keep_middle: bool,
    pub keep_bottom: bool,
}

impl Default for Layout {
    fn default() -> Self {
        resolve(&Map::new())
    }
}

impl Layout {
    pub fn line(&self, line: Line) -> &[Token] {
        match line {
            Line::Top => &self.top,
            Line::Middle => &self.middle,
            Line::Bottom => &self.bottom,
            Line::Hidden => &self.hidden,
        }
    }

    fn line_mut(&mut self, line: Line) -> &mut Vec<Token> {
        match line {
            Line::Top => &mut self.top,
            Line::Middle => &mut self.middle,
            Line::Bottom => &mut self.bottom,
            Line::Hidden => &mut self.hidden,
        }
    }

    pub fn find(&self, key: &str) -> Option<(Line, usize, &Token)> {
        Line::ALL.into_iter().find_map(|line| {
            self.line(line)
                .iter()
                .position(|token| token.key == key)
                .map(|index| (line, index, &self.line(line)[index]))
        })
    }

    pub fn move_token(&self, key: &str, line: Line, index: usize) -> Self {
        let Some((_, _, token)) = self.find(key) else {
            return self.clone();
        };
        if token.id == ItemId::Title && line == Line::Hidden {
            return self.clone();
        }
        let mut next = self.without(key);
        if token.id == ItemId::Spacer && line == Line::Hidden {
            return next;
        }
        let target = next.line_mut(line);
        let index = index.min(target.len());
        target.insert(index, token.clone());
        next
    }

    pub fn set_form(&self, key: &str, form: Form) -> Self {
        let mut next = self.clone();
        for line in Line::ALL {
            for token in next.line_mut(line) {
                if token.key == key && token.id.forms().contains(&form) {
                    token.form = Some(form);
                }
            }
        }
        next
    }

    /// Height is all-or-nothing in both clients, so both collapsible lines follow the choice.
    pub fn set_kept(&self, kept: bool) -> Self {
        Self {
            keep_middle: kept,
            keep_bottom: kept,
            ..self.clone()
        }
    }

    pub fn insert_spacer(&self, line: Line, index: usize) -> (Self, Option<String>) {
        if line == Line::Hidden {
            return (self.clone(), None);
        }
        let used: Vec<&str> = Line::ALL
            .into_iter()
            .flat_map(|line| self.line(line).iter().map(|token| token.key.as_str()))
            .collect();
        let mut n = 0;
        while used.iter().any(|key| *key == format!("spacer-{n}")) {
            n += 1;
        }
        let key = format!("spacer-{n}");
        let mut next = self.clone();
        let target = next.line_mut(line);
        let index = index.min(target.len());
        target.insert(
            index,
            Token {
                id: ItemId::Spacer,
                form: None,
                key: key.clone(),
            },
        );
        (next, Some(key))
    }

    fn without(&self, key: &str) -> Self {
        let mut next = self.clone();
        for line in Line::ALL {
            next.line_mut(line).retain(|token| token.key != key);
        }
        next
    }

    pub fn is_default(&self) -> bool {
        self.stored_lines() == Self::default().stored_lines()
    }

    fn stored_lines(&self) -> Map<String, Value> {
        let mut map = Map::new();
        for line in Line::ALL {
            map.insert(
                line.wire().to_owned(),
                json!(
                    self.line(line)
                        .iter()
                        .map(Token::stored)
                        .collect::<Vec<_>>()
                ),
            );
        }
        let keep: Vec<&str> = [
            self.keep_middle.then_some("middle"),
            self.keep_bottom.then_some("bottom"),
        ]
        .into_iter()
        .flatten()
        .collect();
        map.insert("keep".to_owned(), json!(keep));
        map
    }

    /// A default layout saves as `{}`, matching the web so later defaults still reach the user.
    pub fn to_json(&self) -> Value {
        if self.is_default() {
            return json!({});
        }
        Value::Object(self.stored_lines())
    }
}

fn default_stored(line: Line) -> &'static [&'static str] {
    match line {
        Line::Top => &["projectIcon", "projectName", "spacer", "time"],
        Line::Middle => &["title"],
        Line::Bottom => &[
            "environment:wide",
            "spacer",
            "terminals",
            "subagents",
            "pullRequest",
            "issues",
            "agents",
        ],
        Line::Hidden => &["branch:wide"],
    }
}

fn parse_token(stored: &str) -> Option<(ItemId, Option<Form>)> {
    let (id, form) = stored.split_once(':').unwrap_or((stored, ""));
    let id = ItemId::from_wire(id)?;
    let forms = id.forms();
    let form = if forms.is_empty() {
        None
    } else {
        Some(
            Form::from_wire(form)
                .filter(|form| forms.contains(form))
                .unwrap_or(forms[0]),
        )
    };
    Some((id, form))
}

/// Resolves stored lines onto the defaults, accepting unknown ids and junk like the client does.
pub fn resolve(stored: &Map<String, Value>) -> Layout {
    let has_stored = Line::ALL.iter().any(|line| {
        stored
            .get(line.wire())
            .and_then(Value::as_array)
            .is_some_and(|line| !line.is_empty())
    });
    let keep = if has_stored {
        stored.get("keep").and_then(Value::as_array)
    } else {
        None
    };
    let mut layout = Layout {
        top: Vec::new(),
        middle: Vec::new(),
        bottom: Vec::new(),
        hidden: Vec::new(),
        keep_middle: keep
            .is_some_and(|keep| keep.iter().any(|line| line.as_str() == Some("middle"))),
        keep_bottom: keep
            .is_some_and(|keep| keep.iter().any(|line| line.as_str() == Some("bottom"))),
    };
    if layout.keep_middle || layout.keep_bottom {
        layout.keep_middle = true;
        layout.keep_bottom = true;
    }

    let mut placed: Vec<ItemId> = Vec::new();
    let mut spacers = 0;
    let mut place = |line: Line, id: ItemId, form: Option<Form>| {
        if id == ItemId::Spacer {
            if line != Line::Hidden {
                let token = Token {
                    id,
                    form: None,
                    key: format!("spacer-{spacers}"),
                };
                spacers += 1;
                layout.line_mut(line).push(token);
            }
            return;
        }
        if placed.contains(&id) {
            return;
        }
        placed.push(id);
        let line = if id == ItemId::Title && line == Line::Hidden {
            Line::Middle
        } else {
            line
        };
        layout.line_mut(line).push(Token {
            id,
            form,
            key: id.wire().to_owned(),
        });
    };
    let values = |line: Line| -> Vec<String> {
        if has_stored {
            stored
                .get(line.wire())
                .and_then(Value::as_array)
                .map(|values| {
                    values
                        .iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default()
        } else {
            default_stored(line)
                .iter()
                .map(|value| (*value).to_owned())
                .collect()
        }
    };
    for line in Line::ALL {
        for value in values(line) {
            if let Some((id, form)) = parse_token(&value) {
                place(line, id, form);
            }
        }
    }
    // Items a saved layout never mentions, such as ones added later, take their default line.
    for line in Line::ALL {
        for value in default_stored(line) {
            if let Some((id, form)) = parse_token(value)
                && id != ItemId::Spacer
            {
                place(line, id, form);
            }
        }
    }
    layout
}

pub fn parse(value: Option<&Value>) -> Layout {
    resolve(
        &value
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default(),
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ResolvedLines {
    pub top: Option<Vec<Token>>,
    pub middle: Option<Vec<Token>>,
    pub bottom: Option<Vec<Token>>,
}

impl ResolvedLines {
    pub fn line(&self, line: Line) -> Option<&[Token]> {
        match line {
            Line::Top => self.top.as_deref(),
            Line::Middle => self.middle.as_deref(),
            Line::Bottom => self.bottom.as_deref(),
            Line::Hidden => None,
        }
    }

    pub fn title_line(&self, layout: &Layout) -> Line {
        Line::VISIBLE
            .into_iter()
            .find(|line| {
                self.line(*line)
                    .is_some_and(|tokens| tokens.iter().any(|token| token.id == ItemId::Title))
            })
            .or_else(|| {
                Line::VISIBLE.into_iter().find(|line| {
                    layout
                        .line(*line)
                        .iter()
                        .any(|token| token.id == ItemId::Title)
                })
            })
            .unwrap_or(Line::Middle)
    }
}

/// Folds empty lines and moves a folded line's provider mark to the title line, as the web does.
pub fn resolve_lines(layout: &Layout, has_content: impl Fn(&Token) -> bool) -> ResolvedLines {
    let title_line = Line::VISIBLE
        .into_iter()
        .find(|line| {
            layout
                .line(*line)
                .iter()
                .any(|token| token.id == ItemId::Title)
        })
        .unwrap_or(Line::Middle);
    let folds = |line: Line| {
        if line == Line::Top || line == title_line {
            return false;
        }
        let tokens = layout.line(line);
        let kept = match line {
            Line::Middle => layout.keep_middle,
            Line::Bottom => layout.keep_bottom,
            _ => false,
        } && !tokens.is_empty();
        !kept
            && !tokens.iter().any(|token| {
                token.id != ItemId::Agents && token.id != ItemId::Spacer && has_content(token)
            })
    };
    let folded = [Line::Middle, Line::Bottom]
        .into_iter()
        .filter(|line| folds(*line))
        .collect::<Vec<_>>();
    let folded_agents = folded
        .iter()
        .flat_map(|line| {
            layout
                .line(*line)
                .iter()
                .filter(|token| token.id == ItemId::Agents)
                .cloned()
        })
        .collect::<Vec<_>>();
    let resolve = |line: Line| {
        if folded.contains(&line) {
            None
        } else if line == title_line {
            let mut tokens = layout.line(line).to_vec();
            tokens.extend(folded_agents.clone());
            Some(tokens)
        } else {
            Some(layout.line(line).to_vec())
        }
    };
    ResolvedLines {
        top: resolve(Line::Top),
        middle: resolve(Line::Middle),
        bottom: resolve(Line::Bottom),
    }
}

/// `sidebarCardHeightRem` at the native 16px default.
pub fn card_height(layout: &Layout, lines: &ResolvedLines) -> f32 {
    let title_line = lines.title_line(layout);
    let wrapped = Line::VISIBLE.into_iter().any(|line| {
        layout
            .line(line)
            .iter()
            .any(|token| token.id == ItemId::Title && token.form == Some(Form::Wrap))
    });
    16. + 20.
        + if lines.middle.is_some() { 24. } else { 0. }
        + if lines.bottom.is_some() {
            if title_line == Line::Bottom { 22. } else { 18. }
        } else {
            0.
        }
        + if wrapped { 20. } else { 0. }
}

pub fn line_height(line: Line, title_line: Line) -> f32 {
    match line {
        Line::Top => 20.,
        Line::Middle if title_line == Line::Middle => 24.,
        Line::Bottom if title_line == Line::Bottom => 22.,
        _ => 18.,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ids(tokens: Option<&[Token]>) -> Vec<&'static str> {
        tokens
            .unwrap_or_default()
            .iter()
            .map(|token| token.id.wire())
            .collect()
    }

    #[test]
    fn default_layout_matches_the_client_and_saves_empty() {
        let layout = Layout::default();
        assert_eq!(
            ids(Some(&layout.top)),
            ["projectIcon", "projectName", "spacer", "time"]
        );
        assert_eq!(ids(Some(&layout.middle)), ["title"]);
        assert!(layout.is_default());
        assert_eq!(layout.to_json(), json!({}));
        assert_eq!(card_height(&layout, &resolve_lines(&layout, |_| true)), 78.);
    }

    #[test]
    fn unknown_values_fill_defaults_and_round_trip() {
        let stored = json!({"top": ["", "bogus", "branch:bogus"], "keep": ["middle"]});
        let layout = parse(Some(&stored));
        let placed = Line::ALL
            .into_iter()
            .flat_map(|line| layout.line(line))
            .filter(|token| token.id != ItemId::Spacer)
            .count();
        assert_eq!(placed, ItemId::ALL.len() - 1);
        assert!(!layout.hidden.iter().any(|token| token.id == ItemId::Title));
        assert!(layout.keep_middle && layout.keep_bottom);
        assert_eq!(parse(Some(&layout.to_json())), layout);
    }

    #[test]
    fn edits_keep_items_unique_and_the_title_visible() {
        let mut layout = Layout::default();
        layout = layout.move_token("branch", Line::Bottom, usize::MAX);
        layout = layout.set_form("branch", Form::Compact);
        layout = layout.move_token("title", Line::Hidden, 0);
        assert!(layout.middle.iter().any(|token| token.id == ItemId::Title));
        assert_eq!(
            layout
                .find("branch")
                .map(|(_, _, token)| token.form)
                .unwrap(),
            Some(Form::Compact)
        );
        let (with_spacer, key) = layout.insert_spacer(Line::Bottom, 2);
        assert!(key.is_some());
        assert_eq!(parse(Some(&with_spacer.to_json())), with_spacer);
        assert!(
            with_spacer
                .hidden
                .iter()
                .all(|token| token.id != ItemId::Spacer)
        );
        let without = with_spacer.move_token(&key.unwrap(), Line::Hidden, 0);
        assert!(
            without
                .hidden
                .iter()
                .all(|token| token.id != ItemId::Spacer)
        );
    }

    #[test]
    fn folding_moves_the_provider_to_the_title_line() {
        let layout = Layout::default();
        let lines = resolve_lines(&layout, |_| true);
        assert!(lines.bottom.is_some());
        let lines = resolve_lines(&layout, |_| false);
        assert!(lines.bottom.is_none());
        assert!(
            lines
                .middle
                .as_ref()
                .is_some_and(|tokens| tokens.iter().any(|token| token.id == ItemId::Agents))
        );
    }
}
