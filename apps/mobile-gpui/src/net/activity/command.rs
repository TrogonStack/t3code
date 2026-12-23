//! The program a shell command runs, for "Running vp" style labels.

const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ash", "ksh", "fish"];
const MODIFIERS: &[&str] = &[
    "!",
    "builtin",
    "command",
    "exec",
    "time",
    "noglob",
    "nocorrect",
];
const STOPS: &[&str] = &[
    "and", "begin", "break", "case", "catch", "continue", "coproc", "do", "done", "elif", "else",
    "end", "esac", "exit", "false", "fi", "finally", "for", "foreach", "function", "if", "in",
    "not", "or", "repeat", "return", "select", "switch", "then", "try", "until", "while",
];
const SETUP: &[&str] = &[
    ".",
    ":",
    "[",
    "[[",
    "alias",
    "autoload",
    "bg",
    "bind",
    "bindkey",
    "caller",
    "cd",
    "compgen",
    "complete",
    "compopt",
    "declare",
    "dirs",
    "disown",
    "enable",
    "eval",
    "export",
    "fc",
    "fg",
    "getopts",
    "history",
    "jobs",
    "let",
    "local",
    "logout",
    "mapfile",
    "popd",
    "pushd",
    "read",
    "readarray",
    "readonly",
    "set",
    "setopt",
    "shift",
    "shopt",
    "source",
    "suspend",
    "test",
    "times",
    "trap",
    "true",
    "type",
    "typeset",
    "ulimit",
    "umask",
    "unalias",
    "unset",
    "unsetopt",
    "wait",
];
const VALUE_OPTIONS: &[(&str, &[&str])] = &[
    (
        "env",
        &["-a", "--argv0", "-C", "--chdir", "-S", "-u", "--unset"],
    ),
    (
        "sudo",
        &[
            "-C",
            "--close-from",
            "-D",
            "--chdir",
            "-g",
            "--group",
            "-h",
            "--host",
            "-p",
            "--prompt",
            "-R",
            "--chroot",
            "-r",
            "--role",
            "-T",
            "--command-timeout",
            "-t",
            "--type",
            "-U",
            "--other-user",
            "-u",
            "--user",
        ],
    ),
    ("timeout", &["-k", "--kill-after", "-s", "--signal"]),
];

#[derive(PartialEq)]
enum Token {
    Word(String),
    Break,
}

/// None when a quote never closes, because the command's end is then unknown.
fn tokens(text: &str) -> Option<Vec<Token>> {
    let mut out = Vec::new();
    let mut word: Option<String> = None;
    let mut chars = text.chars().peekable();
    let mut previous = ' ';
    while let Some(c) = chars.next() {
        let before = std::mem::replace(&mut previous, c);
        match c {
            '\\' => match chars.next() {
                Some('\n') => {}
                Some(next) => word.get_or_insert_default().push(next),
                None => word.get_or_insert_default().push('\\'),
            },
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '\'' => break,
                        c => word.push(c),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match chars.next()? {
                        '"' => break,
                        '\\' => match chars.next()? {
                            '\n' => {}
                            c @ ('"' | '\\' | '$' | '`') => word.push(c),
                            c => word.extend(['\\', c]),
                        },
                        c => word.push(c),
                    }
                }
            }
            '#' if word.is_none() => while chars.next_if(|c| *c != '\n').is_some() {},
            '&' if before == '>' || chars.peek() == Some(&'>') => {
                word.get_or_insert_default().push(c)
            }
            ';' | '&' | '|' | '\n' => {
                out.extend(word.take().map(Token::Word));
                out.push(Token::Break);
            }
            c if c.is_whitespace() => out.extend(word.take().map(Token::Word)),
            c => word.get_or_insert_default().push(c),
        }
    }
    out.extend(word.map(Token::Word));
    Some(out)
}

fn base(word: &str) -> &str {
    word.rsplit(['/', '\\']).next().unwrap_or(word)
}

fn assignment(word: &str) -> bool {
    word.split_once('=').is_some_and(|(name, _)| {
        name.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_')
            && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
    })
}

/// The script of `sh -lc "…"`, with its position among the words after the shell.
fn script(words: &[String]) -> Option<(usize, &str)> {
    let mut commands = false;
    let mut at = 0;
    while let Some(word) = words.get(at) {
        if word == "--" || word == "-" {
            at += 1;
            break;
        }
        if !word.starts_with(['-', '+']) {
            break;
        }
        let short = !word.starts_with("--");
        commands |= word == "--command" || (short && word.contains('c'));
        let takes = matches!(word.as_str(), "--rcfile" | "--init-file")
            || (short && word.ends_with(['o', 'O']));
        at += 1 + usize::from(takes);
    }
    commands.then(|| words.get(at).map(|word| (at, word.as_str())))?
}

enum Found {
    Program(String),
    Setup,
    Nothing,
}

fn segment(words: &[String], depth: usize) -> Found {
    let mut words = words;
    loop {
        let Some((word, rest)) = words.split_first() else {
            return Found::Setup;
        };
        words = rest;
        if assignment(word) || MODIFIERS.contains(&word.as_str()) {
            continue;
        }
        if STOPS.contains(&word.as_str()) {
            return Found::Nothing;
        }
        if SETUP.contains(&word.as_str()) {
            return Found::Setup;
        }
        if word.starts_with(|c| "<>(){}[];|&$`#!%@:".contains(c))
            || word.ends_with([')', '{', ']', '}', '`'])
        {
            return Found::Nothing;
        }
        let name = base(word);
        if let Some((_, values)) = VALUE_OPTIONS.iter().find(|(wrapper, _)| *wrapper == name) {
            while let Some((option, rest)) = words.split_first()
                && option.starts_with('-')
            {
                words = rest;
                if option == "--" {
                    break;
                }
                if values.contains(&option.as_str()) {
                    words = words.get(1..).unwrap_or_default();
                }
            }
            if name == "timeout" {
                words = words.get(1..).unwrap_or_default();
            }
            if words.is_empty() {
                return Found::Program(name.into());
            }
            continue;
        }
        if SHELLS.contains(&name)
            && let Some((_, script)) = script(words)
        {
            return program_at(script, depth + 1).map_or(Found::Nothing, Found::Program);
        }
        return if name.is_empty() {
            Found::Nothing
        } else {
            Found::Program(name.into())
        };
    }
}

fn program_at(text: &str, depth: usize) -> Option<String> {
    if depth > 4 {
        return None;
    }
    let mut words = Vec::new();
    let mut segments = 0;
    for token in tokens(text)?.into_iter().chain([Token::Break]) {
        match token {
            Token::Word(word) => words.push(word),
            Token::Break if words.is_empty() => {}
            Token::Break => {
                match segment(&words, depth) {
                    Found::Program(name) => return Some(name),
                    Found::Nothing => return None,
                    Found::Setup => {}
                }
                words.clear();
                segments += 1;
                if segments == 64 {
                    return None;
                }
            }
        }
    }
    None
}

pub fn program(command: &str) -> Option<String> {
    program_at(command.trim(), 0)
}

/// The script alone when the command only wraps it in a shell, with control characters visible.
pub fn display(command: &str) -> String {
    let command = command.trim();
    let words = tokens(command).and_then(|tokens| {
        tokens
            .into_iter()
            .map(|token| match token {
                Token::Word(word) => Some(word),
                Token::Break => None,
            })
            .collect::<Option<Vec<_>>>()
    });
    let inner = words.as_deref().and_then(|words| {
        let (shell, rest) = words.split_first()?;
        let (at, script) = script(rest).filter(|_| SHELLS.contains(&base(shell)))?;
        (at + 1 == rest.len() && !script.trim().is_empty()).then(|| script.trim())
    });
    inner
        .unwrap_or(command)
        .chars()
        .map(|c| match c {
            '\t' | '\n' | '\r' => c,
            '\u{7f}' => '␡',
            '\0'..='\u{1f}' => char::from_u32(0x2400 + c as u32).unwrap_or(c),
            _ => c,
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn programs_are_named_after_setup_wrappers_and_shells() {
        for (command, name) in [
            ("vp test run", Some("vp")),
            ("cd app && FOO=1 /usr/bin/git status", Some("git")),
            ("bash -lc 'cd x; rg \"a b\" src | head'", Some("rg")),
            ("sudo -u me env A=1 timeout 5 node x.js", Some("node")),
            ("echo hi 2>&1", Some("echo")),
            ("# note\nls", Some("ls")),
            ("if true; then ls; fi", None),
            ("(ls)", None),
            ("echo \"open", None),
            ("cd /tmp", None),
            ("", None),
        ] {
            assert_eq!(program(command).as_deref(), name, "{command}");
        }
        assert_eq!(display("/bin/zsh -lc \"git status\""), "git status");
        assert_eq!(display("bash -c 'x' arg"), "bash -c 'x' arg");
        assert_eq!(display("printf \u{1b}[0m"), "printf ␛[0m");
    }
}
