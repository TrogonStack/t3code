//! The Keybindings tab's model: `KeybindingsSettings.logic.ts` and the parts of
//! `packages/shared/src/keybindings.ts` it uses (the default rules, the shortcut and `when`
//! parsers). The server merges and resolves rules; this file only reads them back into rows.

use crate::keybindings::{Rule, Shortcut, When};
use std::collections::BTreeSet;
use std::sync::OnceLock;

/// Call tokens of the Keybindings tab, above every other range.
pub const TOKEN_BASE: u64 = 1 << 53;
pub const MAX_WHEN_DEPTH: usize = 64;
const MAX_KEYBINDINGS: usize = 256;

/// `DEFAULT_KEYBINDINGS` as `(key, command, when)`.
const DEFAULTS: &[(&str, &str, &str)] = &[
    ("mod+b", "sidebar.toggle", ""),
    ("f6", "workspace.focusNext", ""),
    ("shift+f6", "workspace.focusPrevious", ""),
    ("mod+f6", "workspace.focusNext", ""),
    ("mod+shift+f6", "workspace.focusPrevious", ""),
    ("mod+[", "navigation.back", "!terminalFocus"),
    ("mod+]", "navigation.forward", "!terminalFocus"),
    ("mod+j", "terminal.toggle", ""),
    ("mod+alt+b", "rightPanel.toggle", ""),
    ("mod+shift+b", "threadPanel.toggle", "!terminalFocus"),
    (
        "mod+t",
        "rightPanel.new",
        "rightPanelOpen && !terminalFocus",
    ),
    ("mod+d", "terminal.split", "terminalFocus"),
    ("mod+shift+d", "terminal.splitVertical", "terminalFocus"),
    ("mod+n", "terminal.new", "terminalFocus"),
    ("mod+w", "terminal.close", "terminalFocus"),
    ("mod+w", "rightPanel.close", "!terminalFocus"),
    ("mod+shift+t", "view.reopenClosed", ""),
    ("mod+d", "diff.toggle", "!terminalFocus"),
    ("mod+shift+j", "preview.toggle", ""),
    ("mod+r", "preview.refresh", "previewFocus"),
    ("mod+l", "preview.focusUrl", "previewFocus"),
    ("mod+=", "preview.zoomIn", "previewFocus"),
    ("mod++", "preview.zoomIn", "previewFocus"),
    ("mod+-", "preview.zoomOut", "previewFocus"),
    ("mod+0", "preview.resetZoom", "previewFocus"),
    ("mod+k", "commandPalette.toggle", "!terminalFocus"),
    ("mod+p", "filePicker.toggle", "!terminalFocus"),
    ("mod+shift+f", "projectSearch.toggle", "!terminalFocus"),
    ("mod+u", "usage.open", "!terminalFocus"),
    ("mod+alt+a", "theme.select", "!terminalFocus"),
    ("mod+alt+shift+a", "appearance.cycle", "!terminalFocus"),
    ("mod+alt+shift+t", "themeEditor.toggle", ""),
    ("mod+s", "composer.stash", "!terminalFocus"),
    (
        "mod+shift+enter",
        "thread.steerQueuedMessage",
        "!terminalFocus",
    ),
    ("alt+arrowup", "thread.editQueuedMessage", "composerFocus"),
    (
        "mod+enter",
        "composer.sendAlternate",
        "composerFocus && turnRunning",
    ),
    (
        "mod+enter",
        "composer.sendBackground",
        "composerFocus && draftThreadRoute",
    ),
    (
        "mod+alt+enter",
        "composer.sendBackground",
        "composerFocus && draftThreadRoute",
    ),
    (
        "mod+alt+enter",
        "composer.sendAndNewThread",
        "composerFocus && !draftThreadRoute",
    ),
    ("mod+n", "chat.new", "!terminalFocus"),
    ("mod+shift+o", "chat.new", "!terminalFocus"),
    ("mod+shift+n", "chat.newLocal", "!terminalFocus"),
    ("mod+alt+n", "chat.newWithoutProject", "!terminalFocus"),
    ("mod+f", "chat.find", "!terminalFocus && !previewFocus"),
    ("mod+shift+m", "modelPicker.toggle", "!terminalFocus"),
    ("mod+shift+h", "composer.host", "!terminalFocus"),
    ("mod+shift+e", "composer.effort", "!terminalFocus"),
    ("mod+shift+a", "composer.mode", "!terminalFocus"),
    ("mod+shift+x", "composer.workspace", "!terminalFocus"),
    ("mod+shift+g", "composer.branch", "!terminalFocus"),
    ("mod+shift+l", "composer.previousWorktree", "!terminalFocus"),
    ("mod+shift+k", "pullRequest.copyNumber", "!terminalFocus"),
    (
        "mod+shift+arrowup",
        "modelPicker.previousProvider",
        "modelPickerOpen",
    ),
    (
        "mod+shift+arrowdown",
        "modelPicker.nextProvider",
        "modelPickerOpen",
    ),
    ("mod+o", "editor.openFavorite", ""),
    ("mod+shift+[", "thread.previous", ""),
    ("mod+shift+]", "thread.next", ""),
    ("mod+shift+c", "thread.copyReference", "!terminalFocus"),
    ("mod+shift+s", "thread.settle", "!terminalFocus"),
    ("mod+shift+p", "thread.pin", "!terminalFocus"),
    ("mod+z", "thread.undo", "!terminalFocus && !editableFocus"),
];

const USAGE_DEFAULTS: &[(&str, &str, &str)] = &[
    ("c", "usage.cost", "usagePageOpen"),
    ("t", "usage.tokens", "usagePageOpen"),
    ("l", "usage.limits", "usagePageOpen"),
    ("mod+shift+1", "usage.period.day", "usagePageOpen"),
    ("mod+shift+2", "usage.period.week", "usagePageOpen"),
    ("mod+shift+3", "usage.period.month", "usagePageOpen"),
    ("mod+shift+4", "usage.period.quarter", "usagePageOpen"),
];

/// Commands the contract lists besides the jump commands.
const STATIC_COMMANDS: &[&str] = &[
    "workspace.focusNext",
    "workspace.focusPrevious",
    "sidebar.toggle",
    "navigation.back",
    "navigation.forward",
    "terminal.toggle",
    "terminal.split",
    "terminal.splitVertical",
    "terminal.new",
    "terminal.close",
    "rightPanel.toggle",
    "rightPanel.new",
    "threadPanel.toggle",
    "rightPanel.toggleMaximized",
    "rightPanel.close",
    "view.reopenClosed",
    "pullRequest.copyNumber",
    "diff.toggle",
    "preview.toggle",
    "preview.refresh",
    "preview.focusUrl",
    "preview.zoomIn",
    "preview.zoomOut",
    "preview.resetZoom",
    "commandPalette.toggle",
    "filePicker.toggle",
    "projectSearch.toggle",
    "usage.open",
    "theme.select",
    "appearance.cycle",
    "themeEditor.toggle",
    "composer.stash",
    "composer.sendAlternate",
    "composer.sendBackground",
    "composer.sendAndNewThread",
    "composer.host",
    "composer.cycleHost",
    "composer.effort",
    "composer.increaseEffort",
    "composer.decreaseEffort",
    "composer.mode",
    "composer.workspace",
    "composer.previousWorktree",
    "composer.branch",
    "chat.new",
    "chat.newLocal",
    "chat.newWithoutProject",
    "chat.find",
    "editor.openFavorite",
    "usage.cost",
    "usage.tokens",
    "usage.limits",
    "usage.period.day",
    "usage.period.week",
    "usage.period.month",
    "usage.period.quarter",
    "modelPicker.toggle",
    "modelPicker.previousProvider",
    "modelPicker.nextProvider",
    "thread.stop",
    "thread.steerQueuedMessage",
    "thread.editQueuedMessage",
    "thread.previous",
    "thread.next",
    "thread.copyReference",
    "thread.settle",
    "thread.pin",
    "thread.undo",
];

/// Variables the `when` field always knows, ahead of those the default rules use.
const CORE_WHEN_VARIABLES: [&str; 6] = [
    "terminalFocus",
    "terminalOpen",
    "isWeb",
    "isDesktop",
    "true",
    "false",
];

const USAGE_ORDER: [&str; 8] = [
    "usage.open",
    "usage.cost",
    "usage.tokens",
    "usage.limits",
    "usage.period.day",
    "usage.period.week",
    "usage.period.month",
    "usage.period.quarter",
];

pub fn is_mac() -> bool {
    cfg!(target_os = "macos")
}

fn normalize_key(token: &str) -> String {
    match token {
        "space" => " ".to_owned(),
        "esc" => "escape".to_owned(),
        other => other.to_owned(),
    }
}

/// `parseKeybindingShortcut`.
pub fn parse_shortcut(value: &str) -> Option<Shortcut> {
    let lowered = value.to_lowercase();
    let mut tokens: Vec<String> = lowered
        .split('+')
        .map(|token| token.trim().to_owned())
        .collect();
    let mut trailing = 0;
    while tokens.last().is_some_and(|token| token.is_empty()) {
        tokens.pop();
        trailing += 1;
    }
    if trailing > 0 {
        tokens.push("+".to_owned());
    }
    if tokens.is_empty() || tokens.iter().any(|token| token.is_empty()) {
        return None;
    }
    let mut shortcut = Shortcut {
        key: String::new(),
        meta: false,
        ctrl: false,
        shift: false,
        alt: false,
        modifier: false,
    };
    let mut key: Option<String> = None;
    for token in &tokens {
        match token.as_str() {
            "cmd" | "meta" => shortcut.meta = true,
            "ctrl" | "control" => shortcut.ctrl = true,
            "shift" => shortcut.shift = true,
            "alt" | "option" => shortcut.alt = true,
            "mod" => shortcut.modifier = true,
            other => {
                if key.is_some() {
                    return None;
                }
                key = Some(normalize_key(other));
            }
        }
    }
    shortcut.key = key?;
    Some(shortcut)
}

/// `shortcutToKeybindingInput`: mod, meta, ctrl, alt, shift, key.
pub fn shortcut_input(shortcut: &Shortcut) -> String {
    let mut parts: Vec<&str> = Vec::new();
    if shortcut.modifier {
        parts.push("mod");
    }
    if shortcut.meta {
        parts.push("meta");
    }
    if shortcut.ctrl {
        parts.push("ctrl");
    }
    if shortcut.alt {
        parts.push("alt");
    }
    if shortcut.shift {
        parts.push("shift");
    }
    parts.push(match shortcut.key.as_str() {
        " " => "space",
        "escape" => "esc",
        other => other,
    });
    parts.join("+")
}

#[derive(Clone, Debug, PartialEq, Eq)]
enum Token {
    Ident(String),
    Not,
    And,
    Or,
    Open,
    Close,
}

fn tokenize(expression: &str) -> Option<Vec<Token>> {
    let chars: Vec<char> = expression.chars().collect();
    let mut tokens = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        let current = chars[index];
        if current.is_whitespace() {
            index += 1;
        } else if current == '&' && chars.get(index + 1) == Some(&'&') {
            tokens.push(Token::And);
            index += 2;
        } else if current == '|' && chars.get(index + 1) == Some(&'|') {
            tokens.push(Token::Or);
            index += 2;
        } else if current == '!' {
            tokens.push(Token::Not);
            index += 1;
        } else if current == '(' {
            tokens.push(Token::Open);
            index += 1;
        } else if current == ')' {
            tokens.push(Token::Close);
            index += 1;
        } else if current.is_ascii_alphabetic() || current == '_' {
            let start = index;
            while index < chars.len()
                && (chars[index].is_ascii_alphanumeric() || matches!(chars[index], '_' | '.' | '-'))
            {
                index += 1;
            }
            tokens.push(Token::Ident(chars[start..index].iter().collect()));
        } else {
            return None;
        }
    }
    Some(tokens)
}

struct Parser {
    tokens: Vec<Token>,
    index: usize,
}

impl Parser {
    fn primary(&mut self, depth: usize) -> Option<When> {
        if depth > MAX_WHEN_DEPTH {
            return None;
        }
        match self.tokens.get(self.index)?.clone() {
            Token::Ident(name) => {
                self.index += 1;
                Some(When::Identifier(name))
            }
            Token::Open => {
                self.index += 1;
                let inner = self.or(depth + 1)?;
                if self.tokens.get(self.index) != Some(&Token::Close) {
                    return None;
                }
                self.index += 1;
                Some(inner)
            }
            _ => None,
        }
    }

    fn unary(&mut self, depth: usize) -> Option<When> {
        let mut nots = 0;
        while self.tokens.get(self.index) == Some(&Token::Not) {
            self.index += 1;
            nots += 1;
            if nots > MAX_WHEN_DEPTH {
                return None;
            }
        }
        let mut node = self.primary(depth)?;
        for _ in 0..nots {
            node = When::Not(Box::new(node));
        }
        Some(node)
    }

    fn and(&mut self, depth: usize) -> Option<When> {
        let mut left = self.unary(depth)?;
        while self.tokens.get(self.index) == Some(&Token::And) {
            self.index += 1;
            let right = self.unary(depth)?;
            left = When::And(Box::new(left), Box::new(right));
        }
        Some(left)
    }

    fn or(&mut self, depth: usize) -> Option<When> {
        let mut left = self.and(depth)?;
        while self.tokens.get(self.index) == Some(&Token::Or) {
            self.index += 1;
            let right = self.and(depth)?;
            left = When::Or(Box::new(left), Box::new(right));
        }
        Some(left)
    }
}

/// `parseKeybindingWhenExpression`.
pub fn parse_when(expression: &str) -> Option<When> {
    let tokens = tokenize(expression)?;
    if tokens.is_empty() {
        return None;
    }
    let mut parser = Parser { tokens, index: 0 };
    let node = parser.or(0)?;
    (parser.index == parser.tokens.len()).then_some(node)
}

/// `parseWhenExpressionDraft`: an empty draft is no condition, anything else must parse.
pub fn parse_when_draft(expression: &str) -> Result<Option<When>, &'static str> {
    let trimmed = expression.trim();
    if trimmed.is_empty() {
        return Ok(None);
    }
    parse_when(trimmed)
        .map(Some)
        .ok_or("Use variables with !, &&, ||, and parentheses.")
}

fn wrap(node: &When) -> String {
    match node {
        When::Identifier(_) | When::Not(_) => when_expression(Some(node)),
        _ => format!("({})", when_expression(Some(node))),
    }
}

/// `whenAstToExpression`.
pub fn when_expression(node: Option<&When>) -> String {
    match node {
        None => String::new(),
        Some(When::Identifier(name)) => name.clone(),
        Some(When::Not(inner)) => format!("!{}", wrap(inner)),
        Some(When::And(left, right)) => format!("{} && {}", wrap(left), wrap(right)),
        Some(When::Or(left, right)) => format!("{} || {}", wrap(left), wrap(right)),
    }
}

fn identifiers(node: Option<&When>, into: &mut BTreeSet<String>) {
    match node {
        None => {}
        Some(When::Identifier(name)) => {
            into.insert(name.clone());
        }
        Some(When::Not(inner)) => identifiers(Some(inner), into),
        Some(When::And(left, right)) | Some(When::Or(left, right)) => {
            identifiers(Some(left), into);
            identifiers(Some(right), into);
        }
    }
}

fn known_variables() -> &'static BTreeSet<String> {
    static KNOWN: OnceLock<BTreeSet<String>> = OnceLock::new();
    KNOWN.get_or_init(|| {
        let mut known: BTreeSet<String> = CORE_WHEN_VARIABLES
            .iter()
            .map(|v| (*v).to_owned())
            .collect();
        for rule in default_rules() {
            identifiers(rule.when.as_ref(), &mut known);
        }
        known
    })
}

/// `unknownWhenVariables`, sorted.
pub fn unknown_variables(node: Option<&When>) -> Vec<String> {
    let mut used = BTreeSet::new();
    identifiers(node, &mut used);
    used.into_iter()
        .filter(|name| !known_variables().contains(name))
        .collect()
}

pub fn is_known_variable(name: &str) -> bool {
    known_variables().contains(name)
}

/// `buildWhenVariableOptions`: the core variables in their order, then the rest alphabetically.
pub fn variable_options() -> Vec<String> {
    let mut options: Vec<String> = CORE_WHEN_VARIABLES
        .iter()
        .map(|v| (*v).to_owned())
        .collect();
    options.extend(
        known_variables()
            .iter()
            .filter(|name| !CORE_WHEN_VARIABLES.contains(&name.as_str()))
            .cloned(),
    );
    options
}

/// `DEFAULT_WHEN_VARIABLE`.
pub const DEFAULT_WHEN_VARIABLE: &str = CORE_WHEN_VARIABLES[0];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operator {
    And,
    Or,
}

impl Operator {
    pub fn label(self) -> &'static str {
        match self {
            Operator::And => "and",
            Operator::Or => "or",
        }
    }

    fn other(self) -> Self {
        match self {
            Operator::And => Operator::Or,
            Operator::Or => Operator::And,
        }
    }
}

/// An edit to the node at a path of child indexes through the tree the editor draws.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Edit {
    Remove,
    Negate(bool),
    Identifier(String),
    Operator(Operator),
    AddCondition,
    AddGroup,
}

pub fn default_condition() -> When {
    When::Identifier(DEFAULT_WHEN_VARIABLE.to_owned())
}

pub fn default_group(operator: Operator) -> When {
    join(
        operator,
        default_condition(),
        When::Not(Box::new(default_condition())),
    )
}

fn join(operator: Operator, left: When, right: When) -> When {
    let (left, right) = (Box::new(left), Box::new(right));
    match operator {
        Operator::And => When::And(left, right),
        Operator::Or => When::Or(left, right),
    }
}

/// `flattenWhenChildren`.
pub fn flatten(node: &When, operator: Operator) -> Vec<When> {
    match (node, operator) {
        (When::And(left, right), Operator::And) | (When::Or(left, right), Operator::Or) => {
            let mut children = flatten(left, operator);
            children.extend(flatten(right, operator));
            children
        }
        _ => vec![node.clone()],
    }
}

/// `buildWhenExpressionGroup`.
pub fn build_group(children: Vec<When>, operator: Operator) -> Option<When> {
    let mut children = children.into_iter();
    let first = children.next()?;
    Some(children.fold(first, |left, right| join(operator, left, right)))
}

/// `conditionParts`: the identifier and whether it is negated, for a leaf condition.
pub fn condition_parts(node: &When) -> Option<(&str, bool)> {
    match node {
        When::Identifier(name) => Some((name, false)),
        When::Not(inner) => match inner.as_ref() {
            When::Identifier(name) => Some((name, true)),
            _ => None,
        },
        _ => None,
    }
}

pub fn group_operator(node: &When) -> Operator {
    match node {
        When::Or(..) => Operator::Or,
        _ => Operator::And,
    }
}

/// `whenNodeRemoveLabel`.
pub fn remove_label(node: &When, depth: usize) -> &'static str {
    if depth == 0 {
        "Clear all conditions"
    } else if condition_parts(node).is_some() {
        "Remove condition"
    } else {
        "Remove group and its conditions"
    }
}

fn negated(node: &When, on: bool) -> When {
    if let Some((name, _)) = condition_parts(node) {
        let identifier = When::Identifier(name.to_owned());
        return if on {
            When::Not(Box::new(identifier))
        } else {
            identifier
        };
    }
    match (node, on) {
        (When::Not(inner), false) => inner.as_ref().clone(),
        (_, true) => When::Not(Box::new(node.clone())),
        _ => node.clone(),
    }
}

fn is_group(node: &When) -> bool {
    matches!(node, When::And(..) | When::Or(..))
}

fn edit_node(node: &When, path: &[usize], edit: &Edit) -> Option<When> {
    let Some((&index, rest)) = path.split_first() else {
        return match edit {
            Edit::Remove => None,
            Edit::Negate(on) => Some(negated(node, *on)),
            Edit::Identifier(name) => Some(match condition_parts(node) {
                Some((_, true)) => When::Not(Box::new(When::Identifier(name.clone()))),
                Some((_, false)) => When::Identifier(name.clone()),
                None => node.clone(),
            }),
            Edit::Operator(next) => {
                let current = group_operator(node);
                if !is_group(node) || *next == current {
                    return Some(node.clone());
                }
                build_group(flatten(node, current), *next)
            }
            Edit::AddCondition | Edit::AddGroup => {
                if !is_group(node) {
                    return Some(node.clone());
                }
                let operator = group_operator(node);
                let mut children = flatten(node, operator);
                children.push(if *edit == Edit::AddCondition {
                    default_condition()
                } else {
                    default_group(operator.other())
                });
                build_group(children, operator)
            }
        };
    };
    match node {
        When::Identifier(_) => Some(node.clone()),
        When::Not(inner) => match edit_node(inner, path, edit) {
            Some(next) if condition_parts(node).is_none() => Some(When::Not(Box::new(next))),
            _ => Some(node.clone()),
        },
        When::And(..) | When::Or(..) => {
            let operator = group_operator(node);
            let mut children = flatten(node, operator);
            if index >= children.len() {
                return Some(node.clone());
            }
            match edit_node(&children[index], rest, edit) {
                Some(next) => children[index] = next,
                None => {
                    children.remove(index);
                }
            }
            Some(build_group(children, operator).unwrap_or_else(default_condition))
        }
    }
}

/// Applies `edit` to the node at `path` of the tree the editor draws; `None` is no condition.
pub fn apply_edit(root: Option<&When>, path: &[usize], edit: &Edit) -> Option<When> {
    edit_node(root?, path, edit)
}

/// `addRootCondition` and `addRootGroup`.
pub fn add_root(root: Option<When>, group: bool) -> When {
    let added = if group {
        default_group(Operator::Or)
    } else {
        default_condition()
    };
    match root {
        None => added,
        Some(node) => join(Operator::And, node, added),
    }
}

fn jump(prefix: &str, when: &str) -> Vec<(String, String, String)> {
    (1..=9)
        .map(|n| {
            (
                format!("mod+{n}"),
                format!("{prefix}.jump.{n}"),
                when.to_owned(),
            )
        })
        .collect()
}

fn compile(key: &str, command: &str, when: &str) -> Option<Rule> {
    Some(Rule {
        command: command.to_owned(),
        shortcut: parse_shortcut(key)?,
        when: if when.is_empty() {
            None
        } else {
            Some(parse_when(when)?)
        },
    })
}

/// `DEFAULT_RESOLVED_KEYBINDINGS`.
pub fn default_rules() -> &'static [Rule] {
    static RULES: OnceLock<Vec<Rule>> = OnceLock::new();
    RULES.get_or_init(|| {
        let mut rules: Vec<Rule> = DEFAULTS
            .iter()
            .filter_map(|(key, command, when)| compile(key, command, when))
            .collect();
        for (key, command, when) in jump("thread", "!modelPickerOpen && isDesktop")
            .into_iter()
            .chain(jump("modelPicker", "modelPickerOpen && isDesktop"))
        {
            rules.extend(compile(&key, &command, &when));
        }
        rules.extend(
            USAGE_DEFAULTS
                .iter()
                .filter_map(|(key, command, when)| compile(key, command, when)),
        );
        rules
    })
}

/// `mergeWithDefaultKeybindings`.
pub fn merge_with_defaults(custom: &[Rule]) -> Vec<Rule> {
    if custom.is_empty() {
        return default_rules().to_vec();
    }
    let overridden: BTreeSet<&str> = custom.iter().map(|rule| rule.command.as_str()).collect();
    let mut merged: Vec<Rule> = default_rules()
        .iter()
        .filter(|rule| !overridden.contains(rule.command.as_str()))
        .cloned()
        .collect();
    merged.extend(custom.iter().cloned());
    if merged.len() > MAX_KEYBINDINGS {
        merged.drain(..merged.len() - MAX_KEYBINDINGS);
    }
    merged
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Source {
    Default,
    Custom,
    Project,
}

impl Source {
    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "Default",
            Self::Custom => "Custom",
            Self::Project => "Project",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    pub id: String,
    pub command: String,
    pub key: String,
    pub when: String,
    pub source: Source,
    pub default_key: Option<String>,
    pub default_when: String,
    pub shortcut: Shortcut,
    pub conflicts: Vec<String>,
}

impl Row {
    pub fn is_unassigned(&self) -> bool {
        self.when == "false" && self.default_key.as_deref() == Some(self.key.as_str())
    }
}

fn source_of(rule: &Rule) -> Source {
    if rule.command.starts_with("script.") {
        return Source::Project;
    }
    let key = shortcut_input(&rule.shortcut);
    let when = when_expression(rule.when.as_ref());
    let is_default = default_rules().iter().any(|entry| {
        entry.command == rule.command
            && shortcut_input(&entry.shortcut) == key
            && when_expression(entry.when.as_ref()) == when
    });
    if is_default {
        Source::Default
    } else {
        Source::Custom
    }
}

fn default_for(rule: &Rule) -> Option<&'static Rule> {
    let key = shortcut_input(&rule.shortcut);
    let when = when_expression(rule.when.as_ref());
    let defaults = default_rules();
    defaults
        .iter()
        .find(|entry| {
            entry.command == rule.command
                && shortcut_input(&entry.shortcut) == key
                && when_expression(entry.when.as_ref()) == when
        })
        .or_else(|| {
            if when == "false" {
                defaults.iter().find(|entry| {
                    entry.command == rule.command && shortcut_input(&entry.shortcut) == key
                })
            } else {
                None
            }
        })
        .or_else(|| {
            defaults.iter().find(|entry| {
                entry.command == rule.command && when_expression(entry.when.as_ref()) == when
            })
        })
        .or_else(|| defaults.iter().find(|entry| entry.command == rule.command))
}

/// `shortcutConflictKey`.
pub fn conflict_key(shortcut: &Shortcut, mac: bool) -> String {
    let meta = shortcut.meta || (shortcut.modifier && mac);
    let ctrl = shortcut.ctrl || (shortcut.modifier && !mac);
    format!(
        "{}|{}|{}|{}|{}",
        shortcut.key,
        if meta { "meta" } else { "" },
        if ctrl { "ctrl" } else { "" },
        if shortcut.shift { "shift" } else { "" },
        if shortcut.alt { "alt" } else { "" },
    )
}

fn when_conflicts(left: &str, right: &str) -> bool {
    left.is_empty() || right.is_empty() || left == right
}

fn row_id(command: &str, key: &str, when: &str) -> String {
    format!("{command}\0{key}\0{when}")
}

/// `keybindingConflictLabels`.
pub fn conflict_labels(
    rows: &[Row],
    row_id: &str,
    key: &str,
    when: &str,
    mac: bool,
) -> Vec<String> {
    if key.trim().is_empty() {
        return Vec::new();
    }
    let Some(shortcut) = parse_shortcut(key) else {
        return Vec::new();
    };
    let wanted = conflict_key(&shortcut, mac);
    let labels: BTreeSet<String> = rows
        .iter()
        .filter(|candidate| {
            candidate.id != row_id
                && conflict_key(&candidate.shortcut, mac) == wanted
                && when_conflicts(&candidate.when, when)
        })
        .map(|candidate| command_label(&candidate.command))
        .collect();
    labels.into_iter().collect()
}

fn usage_rank(command: &str) -> Option<usize> {
    USAGE_ORDER.iter().position(|ranked| *ranked == command)
}

/// `localeCompare` without the ICU tables: case-insensitive first, then case.
fn locale_compare(left: &str, right: &str) -> std::cmp::Ordering {
    left.to_lowercase()
        .cmp(&right.to_lowercase())
        .then_with(|| right.cmp(left))
}

fn compare_commands(left: &str, right: &str, key: impl Fn(&str) -> String) -> std::cmp::Ordering {
    match (usage_rank(left), usage_rank(right)) {
        (Some(a), Some(b)) => a.cmp(&b),
        (a, b) => locale_compare(
            &key(if a.is_none() { left } else { "usage.cost" }),
            &key(if b.is_none() { right } else { "usage.cost" }),
        ),
    }
}

/// `buildKeybindingRows`.
pub fn build_rows(rules: &[Rule], mac: bool) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::new();
    for rule in rules {
        let default = default_for(rule);
        let key = shortcut_input(&rule.shortcut);
        let when = when_expression(rule.when.as_ref());
        let id = row_id(&rule.command, &key, &when);
        let row = Row {
            id: id.clone(),
            command: rule.command.clone(),
            key,
            when,
            source: source_of(rule),
            default_key: default.map(|entry| shortcut_input(&entry.shortcut)),
            default_when: when_expression(default.and_then(|entry| entry.when.as_ref())),
            shortcut: rule.shortcut.clone(),
            conflicts: Vec::new(),
        };
        // A later rule with the same id replaces the earlier one in place.
        match rows.iter_mut().find(|existing| existing.id == id) {
            Some(existing) => *existing = row,
            None => rows.push(row),
        }
    }
    let snapshot = rows.clone();
    for row in &mut rows {
        row.conflicts = conflict_labels(&snapshot, &row.id, &row.key, &row.when, mac);
    }
    rows.sort_by(|left, right| {
        compare_commands(&left.command, &right.command, str::to_owned)
            .then_with(|| locale_compare(&left.key, &right.key))
    });
    rows
}

/// `filterKeybindingRows`.
pub fn filter_rows<'a>(rows: &'a [Row], query: &str) -> Vec<&'a Row> {
    let query = query.trim().to_lowercase();
    rows.iter()
        .filter(|row| {
            query.is_empty()
                || row.command.to_lowercase().contains(&query)
                || command_label(&row.command).to_lowercase().contains(&query)
                || row.key.to_lowercase().contains(&query)
                || row.when.to_lowercase().contains(&query)
                || row.source.label().to_lowercase().contains(&query)
        })
        .collect()
}

const GROUPS: [(&str, &[&str]); 7] = [
    (
        "Navigation",
        &[
            "sidebar",
            "rightPanel",
            "commandPalette",
            "filePicker",
            "projectSearch",
            "editor",
        ],
    ),
    ("Threads", &["thread", "chat", "pullRequest"]),
    ("Composer", &["composer", "modelPicker"]),
    ("Terminal", &["terminal"]),
    ("Preview & diff", &["preview", "diff"]),
    ("Appearance", &["theme", "appearance", "themeEditor"]),
    ("Project scripts", &["script"]),
];

/// `groupKeybindingRows`: the groups that have rows, in the web's order.
pub fn group_rows<'a>(rows: &[&'a Row]) -> Vec<(&'static str, Vec<&'a Row>)> {
    let mut groups: Vec<(&'static str, Vec<&'a Row>)> = GROUPS
        .iter()
        .map(|(title, _)| (*title, Vec::new()))
        .chain([("Other", Vec::new())])
        .collect();
    for row in rows {
        let prefix = row.command.split('.').next().unwrap_or("");
        let index = GROUPS
            .iter()
            .position(|(_, prefixes)| prefixes.contains(&prefix))
            .unwrap_or(GROUPS.len());
        groups[index].1.push(row);
    }
    groups.retain(|(_, rows)| !rows.is_empty());
    groups
}

fn title_case(segment: &str) -> String {
    let mut spaced = String::new();
    let mut previous: Option<char> = None;
    for c in segment.chars() {
        if c.is_ascii_uppercase()
            && previous.is_some_and(|p| p.is_ascii_lowercase() || p.is_ascii_digit())
        {
            spaced.push(' ');
        }
        spaced.push(c);
        previous = Some(c);
    }
    spaced
        .split(|c: char| c == '-' || c == '_' || c.is_whitespace())
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            chars
                .next()
                .map(|first| first.to_uppercase().collect::<String>() + chars.as_str())
                .unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// `commandLabel`.
pub fn command_label(command: &str) -> String {
    let special = match command {
        "workspace.focusNext" => "Focus Next Workspace Area",
        "workspace.focusPrevious" => "Focus Previous Workspace Area",
        "composer.sendAlternate" => "Composer: Opposite Queue or Steer Action",
        "composer.sendBackground" => "Composer: Start in Background",
        "composer.sendAndNewThread" => "Composer: Send and Start New Thread",
        "thread.steerQueuedMessage" => "Queue: Send First Queued Message",
        "thread.editQueuedMessage" => "Queue: Edit Last Queued Message",
        "thread.copyReference" => "Pull Request: Copy Link or Thread",
        "usage.cost" => "Usage: Cost",
        "usage.tokens" => "Usage: Tokens",
        "usage.limits" => "Usage: Limits",
        "usage.period.day" => "Usage: Period: Past 24h",
        "usage.period.week" => "Usage: Period: 7 days",
        "usage.period.month" => "Usage: Period: 30 days",
        "usage.period.quarter" => "Usage: Period: 90 days",
        "view.reopenClosed" => "Reopen Closed Tab",
        "preview.focusUrl" => "Preview: Focus URL",
        _ => "",
    };
    if !special.is_empty() {
        return special.to_owned();
    }
    if let Some(id) = command
        .strip_prefix("script.")
        .and_then(|rest| rest.strip_suffix(".run"))
    {
        return format!("Run Script: {}", title_case(id));
    }
    command
        .split('.')
        .map(title_case)
        .collect::<Vec<_>>()
        .join(": ")
}

/// `buildKeybindingCommandOptions`: the contract's commands, the jump commands and every command
/// in the config, by label.
pub fn command_options(rules: &[Rule]) -> Vec<String> {
    let mut commands: Vec<String> = STATIC_COMMANDS.iter().map(|c| (*c).to_owned()).collect();
    for prefix in ["thread", "modelPicker"] {
        commands.extend((1..=9).map(|n| format!("{prefix}.jump.{n}")));
    }
    for rule in rules {
        if !commands.contains(&rule.command) {
            commands.push(rule.command.clone());
        }
    }
    commands.sort_by(|left, right| compare_commands(left, right, command_label));
    commands
}

/// `keybindingValueForCommand`: the last rule of `command`, as input text.
pub fn value_for_command(rules: &[Rule], command: &str) -> Option<String> {
    rules
        .iter()
        .rev()
        .find(|rule| rule.command == command)
        .map(|rule| {
            let s = &rule.shortcut;
            let mut parts: Vec<&str> = Vec::new();
            if s.modifier {
                parts.push("mod");
            }
            if s.ctrl {
                parts.push("ctrl");
            }
            if s.meta {
                parts.push("meta");
            }
            if s.alt {
                parts.push("alt");
            }
            if s.shift {
                parts.push("shift");
            }
            parts.push(match s.key.as_str() {
                " " => "space",
                "escape" => "esc",
                other => other,
            });
            parts.join("+")
        })
}

fn matches_settings_context(when: &When, mac: bool) -> bool {
    match when {
        When::Identifier(name) => match name.as_str() {
            "true" | "isDesktop" => true,
            "isMac" => mac,
            _ => false,
        },
        When::Not(inner) => !matches_settings_context(inner, mac),
        When::And(left, right) => {
            matches_settings_context(left, mac) && matches_settings_context(right, mac)
        }
        When::Or(left, right) => {
            matches_settings_context(left, mac) || matches_settings_context(right, mac)
        }
    }
}

pub fn settings_shortcut_label(rules: &[Rule], command: &str, mac: bool) -> Option<String> {
    let mut claimed = BTreeSet::new();
    let shortcut = &rules
        .iter()
        .rev()
        .filter(|rule| {
            rule.when
                .as_ref()
                .is_none_or(|when| matches_settings_context(when, mac))
        })
        .filter(|rule| claimed.insert(conflict_key(&rule.shortcut, mac)))
        .find(|rule| rule.command == command)?
        .shortcut;
    let key = match shortcut.key.as_str() {
        " " => "Space".to_owned(),
        "escape" => "Esc".to_owned(),
        "arrowup" => "Up".to_owned(),
        "arrowdown" => "Down".to_owned(),
        "arrowleft" => "Left".to_owned(),
        "arrowright" => "Right".to_owned(),
        "pageup" => "PageUp".to_owned(),
        "pagedown" => "PageDown".to_owned(),
        other => title_case(other),
    };
    let parts = [
        (
            shortcut.ctrl || (shortcut.modifier && !mac),
            if mac { "\u{2303}" } else { "Ctrl" },
        ),
        (shortcut.alt, if mac { "\u{2325}" } else { "Alt" }),
        (shortcut.shift, if mac { "\u{21e7}" } else { "Shift" }),
        (
            shortcut.meta || (shortcut.modifier && mac),
            if mac { "\u{2318}" } else { "Meta" },
        ),
    ];
    Some(
        parts
            .into_iter()
            .filter_map(|(selected, label)| selected.then_some(label))
            .chain([key.as_str()])
            .collect::<Vec<_>>()
            .join(if mac { "" } else { "+" }),
    )
}

/// One piece of a shortcut as the pill shows it (`KeybindingPill`).
pub fn pill_parts(input: &str, mac: bool) -> Vec<String> {
    let mut tokens: Vec<&str> = input.split('+').collect();
    let mut trailing = 0;
    while tokens.last() == Some(&"") {
        tokens.pop();
        trailing += 1;
    }
    if trailing > 0 {
        tokens.push("+");
    }
    tokens
        .into_iter()
        .map(|token| match token.to_lowercase().as_str() {
            "mod" if mac => "\u{2318}".to_owned(),
            "mod" => "Ctrl".to_owned(),
            "meta" | "cmd" if mac => "\u{2318}".to_owned(),
            "meta" | "cmd" => "Meta".to_owned(),
            "shift" => "\u{21e7}".to_owned(),
            "alt" | "option" if mac => "\u{2325}".to_owned(),
            "alt" | "option" => "Alt".to_owned(),
            "ctrl" | "control" if mac => "\u{2303}".to_owned(),
            "ctrl" | "control" => "Ctrl".to_owned(),
            "arrowup" => "\u{2191}".to_owned(),
            "arrowdown" => "\u{2193}".to_owned(),
            "arrowleft" => "\u{2190}".to_owned(),
            "arrowright" => "\u{2192}".to_owned(),
            "esc" | "escape" => "Esc".to_owned(),
            other if other.chars().count() == 1 => other.to_uppercase(),
            other => title_case(other),
        })
        .collect()
}

/// The key token of a pressed key, as the web's `keybindingFromKeyboardEvent` names it; `None`
/// for a modifier on its own.
fn key_token(key: &str) -> Option<String> {
    let token = match key {
        "shift" | "control" | "alt" | "platform" | "function" | "" => return None,
        "up" => "arrowup",
        "down" => "arrowdown",
        "left" => "arrowleft",
        "right" => "arrowright",
        other => other,
    };
    Some(token.to_lowercase())
}

/// A pressed key as the input text a rule stores (`mod+k`), for the shortcut recorder.
pub fn record_input(
    key: &str,
    (control, alt, shift, platform): (bool, bool, bool, bool),
    mac: bool,
) -> Option<String> {
    let token = key_token(key)?;
    let (modifier, meta, ctrl) = if mac {
        (platform, false, control)
    } else {
        (control, platform, false)
    };
    let mut parts: Vec<&str> = Vec::new();
    if modifier {
        parts.push("mod");
    }
    if meta {
        parts.push("meta");
    }
    if ctrl {
        parts.push("ctrl");
    }
    if alt {
        parts.push("alt");
    }
    if shift {
        parts.push("shift");
    }
    parts.push(&token);
    Some(parts.join("+"))
}

/// The `command`/`key`/`when` target of a rule on the wire (`ServerRemoveKeybindingInput`).
pub fn target_payload(command: &str, key: &str, when: &str) -> serde_json::Value {
    let mut target = serde_json::json!({ "command": command, "key": key });
    if !when.trim().is_empty() {
        target["when"] = serde_json::Value::String(when.to_owned());
    }
    target
}

/// `saveKeybinding`'s payload: the key and `when` trimmed, `replace` as the row had them.
pub fn upsert_payload(
    command: &str,
    key: &str,
    when: &str,
    replace: Option<serde_json::Value>,
) -> serde_json::Value {
    let mut payload = target_payload(command, key.trim(), when.trim());
    if let Some(replace) = replace {
        payload["replace"] = replace;
    }
    payload
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts_round_trip() {
        for input in ["mod+b", "mod+shift+f6", "mod++", "alt+arrowup", "c"] {
            let shortcut = parse_shortcut(input).unwrap();
            assert_eq!(shortcut_input(&shortcut), input);
        }
        assert!(parse_shortcut("a+b").is_none());
        assert_eq!(parse_shortcut("cmd+space").unwrap().key, " ");
    }

    fn tree(text: &str) -> Option<When> {
        parse_when_draft(text).unwrap()
    }

    fn edited(text: &str, path: &[usize], edit: Edit) -> String {
        when_expression(apply_edit(tree(text).as_ref(), path, &edit).as_ref())
    }

    #[test]
    fn tree_edits_follow_the_web_builder() {
        assert_eq!(edited("a && b && c", &[1], Edit::Remove), "a && c");
        assert_eq!(edited("a && b", &[], Edit::Remove), "");
        assert_eq!(edited("a && (b || c)", &[1, 0], Edit::Remove), "a && c");
        assert_eq!(edited("a && b", &[0], Edit::Negate(true)), "!a && b");
        assert_eq!(edited("!a && b", &[0], Edit::Negate(false)), "a && b");
        assert_eq!(
            edited("!a && b", &[0], Edit::Identifier("c".into())),
            "!c && b"
        );
        assert_eq!(
            edited("a && b && c", &[], Edit::Operator(Operator::Or)),
            "(a || b) || c"
        );
        assert_eq!(
            edited("a && (b || c)", &[1], Edit::Operator(Operator::And)),
            "a && (b && c)"
        );
        assert_eq!(
            edited("a && b", &[], Edit::AddCondition),
            "(a && b) && terminalFocus"
        );
        assert_eq!(
            edited("a && b", &[], Edit::AddGroup),
            "(a && b) && (terminalFocus || !terminalFocus)"
        );
        assert_eq!(
            edited("a || b", &[], Edit::AddGroup),
            "(a || b) || (terminalFocus && !terminalFocus)"
        );
        assert_eq!(edited("!(a || b)", &[], Edit::Negate(false)), "a || b");
        assert_eq!(edited("!(a || b)", &[1], Edit::Remove), "!a");
        assert_eq!(
            edited("!(a || b)", &[0], Edit::Identifier("c".into())),
            "!(c || b)"
        );
    }

    #[test]
    fn root_additions_join_with_and() {
        assert_eq!(
            when_expression(Some(&add_root(None, false))),
            "terminalFocus"
        );
        assert_eq!(
            when_expression(Some(&add_root(None, true))),
            "terminalFocus || !terminalFocus"
        );
        assert_eq!(
            when_expression(Some(&add_root(tree("a || b"), false))),
            "(a || b) && terminalFocus"
        );
        assert_eq!(
            when_expression(Some(&add_root(tree("a"), true))),
            "a && (terminalFocus || !terminalFocus)"
        );
    }

    #[test]
    fn conditions_and_labels() {
        let node = tree("!a").unwrap();
        assert_eq!(condition_parts(&node), Some(("a", true)));
        assert_eq!(condition_parts(&tree("!(a || b)").unwrap()), None);
        assert_eq!(remove_label(&node, 0), "Clear all conditions");
        assert_eq!(remove_label(&node, 1), "Remove condition");
        assert_eq!(
            remove_label(&tree("a || b").unwrap(), 1),
            "Remove group and its conditions"
        );
    }

    #[test]
    fn variable_options_lead_with_the_core_variables() {
        let options = variable_options();
        assert_eq!(&options[..6], CORE_WHEN_VARIABLES);
        assert!(options.len() > 6);
        assert!(options.iter().all(|name| is_known_variable(name)));
        assert!(!is_known_variable("mystery"));
    }

    #[test]
    fn when_expressions_parse_and_print() {
        let node = parse_when("!terminalFocus && (a || b)").unwrap();
        assert_eq!(when_expression(Some(&node)), "!terminalFocus && (a || b)");
        assert!(parse_when("a &&").is_none());
        assert!(parse_when("(a").is_none());
        assert_eq!(parse_when_draft("  "), Ok(None));
        assert!(parse_when_draft("a b").is_err());
    }

    #[test]
    fn defaults_all_compile() {
        let compiled = default_rules().len();
        let listed = DEFAULTS.len() + USAGE_DEFAULTS.len() + 18;
        assert_eq!(compiled, listed);
    }

    #[test]
    fn rows_mark_source_default_and_conflicts() {
        let rows = build_rows(&merge_with_defaults(&[]), true);
        assert!(rows.iter().all(|row| row.source == Source::Default));
        let toggle = rows.iter().find(|r| r.command == "sidebar.toggle").unwrap();
        assert!(toggle.conflicts.is_empty());
        // mod+shift+d is bound twice with when clauses that cannot both hold, but the web only
        // compares equality or emptiness, so they differ and do not conflict.
        let split = rows
            .iter()
            .find(|r| r.command == "terminal.splitVertical")
            .unwrap();
        assert!(split.conflicts.is_empty());
        // mod+d: terminal.split has `terminalFocus`, diff.toggle `!terminalFocus`: no conflict.
        // mod+n: chat.new and terminal.new likewise.
        let custom = Rule {
            command: "sidebar.toggle".to_owned(),
            shortcut: parse_shortcut("mod+k").unwrap(),
            when: None,
        };
        let rows = build_rows(&merge_with_defaults(&[custom]), true);
        let toggle = rows.iter().find(|r| r.command == "sidebar.toggle").unwrap();
        assert_eq!(toggle.source, Source::Custom);
        assert_eq!(toggle.default_key.as_deref(), Some("mod+b"));
        assert_eq!(toggle.conflicts, vec!["Command Palette: Toggle".to_owned()]);
    }

    #[test]
    fn an_unassigned_shortcut_keeps_the_matching_default() {
        let disabled = compile("mod+shift+o", "chat.new", "false").unwrap();
        let rows = build_rows(&[disabled], true);
        assert!(rows[0].is_unassigned());
        assert_eq!(rows[0].default_key.as_deref(), Some("mod+shift+o"));
        assert_eq!(rows[0].default_when, "!terminalFocus");

        let custom = compile("mod+shift+9", "chat.new", "false").unwrap();
        assert!(!build_rows(&[custom], true)[0].is_unassigned());
    }

    #[test]
    fn labels_follow_the_web() {
        assert_eq!(command_label("sidebar.toggle"), "Sidebar: Toggle");
        assert_eq!(command_label("thread.jump.3"), "Thread: Jump: 3");
        assert_eq!(
            command_label("script.run-tests.run"),
            "Run Script: Run Tests"
        );
        assert_eq!(command_label("usage.period.week"), "Usage: Period: 7 days");
        assert_eq!(command_label("composer.cycleHost"), "Composer: Cycle Host");
    }

    #[test]
    fn settings_shortcuts_include_modifiers_and_skip_shadowed_rules() {
        let action = "script.test.run";
        let rules = [
            compile("mod+shift+y", action, "isDesktop").unwrap(),
            compile("mod+shift+y", "chat.new", "terminalFocus").unwrap(),
        ];
        assert_eq!(
            settings_shortcut_label(&rules, action, true).as_deref(),
            Some("\u{21e7}\u{2318}Y")
        );
        assert_eq!(
            settings_shortcut_label(&rules, action, false).as_deref(),
            Some("Ctrl+Shift+Y")
        );
        let shadowed = [
            rules[0].clone(),
            compile("meta+shift+y", "chat.new", "").unwrap(),
        ];
        assert_eq!(settings_shortcut_label(&shadowed, action, true), None);
    }

    #[test]
    fn groups_keep_the_web_order() {
        let rows = build_rows(&merge_with_defaults(&[]), true);
        let refs: Vec<&Row> = rows.iter().collect();
        let titles: Vec<_> = group_rows(&refs).into_iter().map(|g| g.0).collect();
        assert_eq!(titles.first(), Some(&"Navigation"));
        assert_eq!(titles.last(), Some(&"Other"));
    }

    #[test]
    fn rows_match_the_web_output() {
        let custom: Vec<Rule> = [
            ("mod+shift+9", "chat.new", "!terminalFocus"),
            ("mod+alt+9", "chat.new", ""),
            ("mod+y", "script.build.run", ""),
            (
                "mod+shift+y",
                "script.test-all.run",
                "isDesktop || !terminalFocus",
            ),
            ("ctrl+k", "commandPalette.toggle", ""),
            ("mod+k", "terminal.clear", ""),
        ]
        .iter()
        .filter_map(|(key, command, when)| compile(key, command, when))
        .collect();
        let mut out = String::new();
        for (name, rules) in [("defaults", Vec::new()), ("custom", custom)] {
            let rows = build_rows(&merge_with_defaults(&rules), true);
            for (suffix, query) in [
                ("", ""),
                (":search:ctrl", "  Ctrl "),
                (":search:usage", "usage"),
            ] {
                if name == "custom" && suffix.is_empty() {
                    continue;
                }
                out.push_str(&format!("# {name}{suffix}\n"));
                let shown = filter_rows(&rows, query);
                for (title, members) in group_rows(&shown) {
                    out.push_str(&format!("## {title}\n"));
                    for row in members {
                        out.push_str(&format!(
                            "{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
                            command_label(&row.command),
                            row.key,
                            row.when,
                            row.source.label(),
                            row.default_key.as_deref().unwrap_or("-"),
                            row.default_when,
                            row.conflicts.join("|"),
                        ));
                    }
                }
            }
        }
        let expected = include_str!("testdata/keybinding_rows.web.txt");
        assert_eq!(out, expected);
    }

    #[test]
    fn pills_show_symbols_on_mac() {
        assert_eq!(
            pill_parts("mod+shift+k", true),
            ["\u{2318}", "\u{21e7}", "K"]
        );
        assert_eq!(pill_parts("mod++", false), ["Ctrl", "+"]);
    }

    #[test]
    fn unknown_variables_are_listed() {
        let node = parse_when("terminalFocus && mystery").unwrap();
        assert_eq!(unknown_variables(Some(&node)), vec!["mystery".to_owned()]);
    }

    #[test]
    fn records_pressed_keys_like_the_web() {
        assert_eq!(
            record_input("k", (false, false, false, true), true).as_deref(),
            Some("mod+k")
        );
        assert_eq!(
            record_input("k", (true, false, true, false), true).as_deref(),
            Some("ctrl+shift+k")
        );
        assert_eq!(
            record_input("k", (true, false, false, false), false).as_deref(),
            Some("mod+k")
        );
        assert_eq!(
            record_input("up", (false, true, false, false), false).as_deref(),
            Some("alt+arrowup")
        );
        assert_eq!(
            record_input("shift", (false, false, true, false), true),
            None
        );
    }

    #[test]
    fn payloads_trim_and_omit_empty_when() {
        let replace = target_payload("terminal.toggle", "mod+j", "");
        assert_eq!(
            upsert_payload("terminal.toggle", " mod+k ", "  ", Some(replace.clone())),
            serde_json::json!({
                "command": "terminal.toggle",
                "key": "mod+k",
                "replace": { "command": "terminal.toggle", "key": "mod+j" },
            })
        );
        assert_eq!(
            target_payload("a", "mod+k", "terminalFocus"),
            serde_json::json!({ "command": "a", "key": "mod+k", "when": "terminalFocus" })
        );
    }
}
