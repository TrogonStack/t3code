//! Reads a pull request to link from a pasted address, a checkout command or a number.
use regex::Regex;
use serde_json::Value;
use std::sync::LazyLock;
use url::Url;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub host: String,
    pub repository: String,
    pub number: u64,
    pub url: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    Unreadable,
    NoRepository,
    NoAddress,
}

/// The repository a bare number belongs to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Home {
    pub provider: Option<String>,
    repository: String,
    key: String,
    remote: Option<String>,
    web: Option<String>,
}

const MAX_NUMBER: u64 = (1 << 53) - 1;

static COMMANDS: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    [
        r"(?i)^(?:gh\s+pr|glab\s+mr|origin\s+pr|cafe\s+pr|src\s+pr)\s+checkout\s+(\S.*)$",
        r"(?i)^(?:fj|gt)\s+pr\s+(?:checkout|co)\s+(\S.*)$",
        r"(?i)^tea\s+(?:pr|pulls?)\s+(?:checkout|co)\s+(\S.*)$",
        r"(?i)^az\s+repos\s+pr\s+checkout\s+(?:.*\s)?--id[\s=]+(\d+)(?:\s.*)?$",
    ]
    .iter()
    .filter_map(|pattern| Regex::new(pattern).ok())
    .collect()
});

fn canonical(path: &str) -> String {
    let mut bytes = Vec::with_capacity(path.len());
    let mut rest = path.as_bytes();
    while let Some((&byte, tail)) = rest.split_first() {
        let escaped = (byte == b'%')
            .then(|| tail.get(..2))
            .flatten()
            .and_then(|hex| u8::from_str_radix(std::str::from_utf8(hex).ok()?, 16).ok());
        bytes.push(escaped.unwrap_or(byte));
        rest = if escaped.is_some() { &tail[2..] } else { tail };
    }
    String::from_utf8(bytes)
        .unwrap_or_else(|_| path.into())
        .to_lowercase()
}

fn number(text: &str) -> Option<u64> {
    (!text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit()))
        .then(|| text.parse().ok())
        .flatten()
        .filter(|number| (1..=MAX_NUMBER).contains(number))
}

/// `{repository}/{route}/{number}`, with anything after the number ignored.
fn route<'a>(
    segments: &[&'a str],
    route: &[&str],
    depth: std::ops::RangeInclusive<usize>,
) -> Option<(Vec<&'a str>, u64)> {
    let last = segments.len().checked_sub(route.len() + 1)?;
    depth
        .filter(|&at| at <= last)
        .filter(|&at| segments[at..].starts_with(route))
        .filter(|&at| segments[..at].iter().all(|segment| !segment.is_empty()))
        .find_map(|at| Some((segments[..at].to_vec(), number(segments[at + route.len()])?)))
}

fn address(input: &str) -> Option<Reference> {
    let url = Url::parse(input).ok()?;
    if !matches!(url.scheme(), "http" | "https") {
        return None;
    }
    let host = url.host_str()?.to_lowercase();
    let segments: Vec<&str> = url.path().trim_start_matches('/').split('/').collect();
    let read = |host: &str, (repository, number): (Vec<&str>, u64), url: Option<String>| {
        Some(Reference {
            host: host.into(),
            repository: canonical(&repository.join("/")),
            number,
            url: url.unwrap_or_else(|| input.into()),
        })
    };
    let any = segments.len();
    match host.as_str() {
        "git.cafe" | "staging.git.cafe" => {
            let found = route(&segments, &["pull"], 2..=2)
                .or_else(|| route(&segments, &["pulls"], 2..=2))?;
            let mut link = read(&host, found, None)?;
            link.url = format!("https://{host}/{}/pulls/{}", link.repository, link.number);
            return Some(link);
        }
        "source.tanstack.com" => {
            let (mut repository, number) = route(&segments, &["pull"], 2..=2)?;
            if let Some(owner) = repository.first_mut() {
                *owner = owner
                    .strip_prefix('@')
                    .or_else(|| owner.strip_prefix("%40"))
                    .unwrap_or(owner);
            }
            return read(&host, (repository, number), None);
        }
        "cursor.com" | "www.cursor.com" if segments.first() == Some(&"codebase") => {
            return read(
                "origin.cursor.com",
                route(&segments[1..], &["pull"], 2..=2)?,
                None,
            );
        }
        _ => {}
    }
    if let Some(found) = route(&segments, &["pullrequest"], 2..=any)
        && found.0.iter().rev().nth(1) == Some(&"_git")
    {
        return read(&host, found, None);
    }
    if let Some(found) = route(&segments, &["-", "merge_requests"], 2..=any)
        .or_else(|| route(&segments, &["pull"], 2..=2))
        .or_else(|| route(&segments, &["pulls"], 2..=any))
    {
        return read(&host, found, None);
    }
    if host.split('.').any(|label| label == "bitbucket") {
        return read(&host, route(&segments, &["pull-requests"], 2..=2)?, None);
    }
    None
}

fn origin(host: &str, remote: Option<&str>) -> String {
    remote
        .and_then(|remote| Url::parse(remote).ok())
        .filter(|url| matches!(url.scheme(), "http" | "https"))
        .filter(|url| {
            let name = url.host_str().unwrap_or_default();
            let with_port = url.port().map(|port| format!("{name}:{port}"));
            name.eq_ignore_ascii_case(host)
                || with_port.is_some_and(|name| name.eq_ignore_ascii_case(host))
        })
        .map_or_else(
            || format!("https://{host}"),
            |url| url.origin().ascii_serialization(),
        )
}

impl Home {
    pub fn read(identity: &Value) -> Option<Self> {
        let field = |key: &str| identity[key].as_str().map(str::to_owned);
        Some(Self {
            provider: field("provider"),
            repository: field("displayName").or_else(|| {
                Some(format!(
                    "{}/{}",
                    identity["owner"].as_str()?,
                    identity["name"].as_str()?
                ))
            })?,
            key: field("canonicalKey")?.to_lowercase(),
            remote: identity["locator"]["remoteUrl"].as_str().map(str::to_owned),
            web: field("webUrl").filter(|url| !url.is_empty()),
        })
    }

    fn host(&self) -> String {
        let named = || self.key.split('/').next().unwrap_or_default().to_owned();
        if self.provider.as_deref() != Some("forgejo") {
            return named();
        }
        [&self.web, &self.remote]
            .into_iter()
            .flatten()
            .filter_map(|url| Url::parse(url).ok())
            .filter(|url| matches!(url.scheme(), "http" | "https"))
            .find_map(|url| {
                let host = url.host_str()?.to_lowercase();
                Some(
                    url.port()
                        .map_or(host.clone(), |port| format!("{host}:{port}")),
                )
            })
            .unwrap_or_else(named)
    }

    fn request_url(&self, number: u64) -> Option<String> {
        let host = self.host();
        let repository = &self.repository;
        let remote = self.remote.as_deref();
        let plain = || format!("https://{host}/{repository}");
        let served = |host: &str| format!("{}/{repository}", origin(host, remote));
        let (base, route) = match self.provider.as_deref()? {
            "github" => (served(&host), "pull"),
            "gitlab" if host == "altssh.gitlab.com" => (served("gitlab.com"), "-/merge_requests"),
            "gitlab" => (served(&host), "-/merge_requests"),
            "forgejo" => (served(&host), "pulls"),
            "azure-devops" => (served(&host), "pullrequest"),
            "bitbucket" => (plain(), "pull-requests"),
            "gitcafe" => (plain(), "pulls"),
            "tanstack-source" => (format!("https://{host}/@{repository}"), "pull"),
            "cursor-origin" => {
                return Some(format!(
                    "https://cursor.com/codebase/{repository}/pull/{number}"
                ));
            }
            _ => return None,
        };
        let base = self.web.clone().unwrap_or(base);
        Some(format!("{}/{route}/{number}", base.trim_end_matches('/')))
    }
}

pub fn resolve(input: &str, home: Option<&Home>) -> Result<Reference, Refusal> {
    let input = input.trim();
    if let Some(link) = address(input) {
        return Ok(link);
    }
    let named = COMMANDS
        .iter()
        .find_map(|command| Some(command.captures(input)?.get(1)?.as_str().trim()))
        .unwrap_or(input);
    if let Some(link) = address(named) {
        return Ok(link);
    }
    let number = number(named.strip_prefix('#').unwrap_or(named)).ok_or(Refusal::Unreadable)?;
    let url = home
        .ok_or(Refusal::NoRepository)?
        .request_url(number)
        .ok_or(Refusal::NoAddress)?;
    let link = address(&url).ok_or(Refusal::NoAddress)?;
    Ok(Reference { url, ..link })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn a_pasted_address_names_its_host_repository_and_number() {
        for (input, host, repository, number) in [
            (
                "https://github.com/Acme/Web/pull/42/files",
                "github.com",
                "acme/web",
                42,
            ),
            (
                "gh pr checkout https://github.com/acme/web/pull/7",
                "github.com",
                "acme/web",
                7,
            ),
            (
                "https://gitlab.com/a/b/c/-/merge_requests/3",
                "gitlab.com",
                "a/b/c",
                3,
            ),
            (
                "https://dev.azure.com/org/pro%20ject/_git/repo/pullrequest/9",
                "dev.azure.com",
                "org/pro ject/_git/repo",
                9,
            ),
            (
                "https://code.example.com:3000/a/b/pulls/5",
                "code.example.com",
                "a/b",
                5,
            ),
            (
                "https://bitbucket.org/a/b/pull-requests/6",
                "bitbucket.org",
                "a/b",
                6,
            ),
            (
                "https://cursor.com/codebase/a/b/pull/8",
                "origin.cursor.com",
                "a/b",
                8,
            ),
            (
                "https://source.tanstack.com/@a/b/pull/2",
                "source.tanstack.com",
                "a/b",
                2,
            ),
        ] {
            let link = resolve(input, None).unwrap();
            assert_eq!(
                (link.host.as_str(), link.repository.as_str(), link.number),
                (host, repository, number),
                "{input}"
            );
        }
        let cafe = resolve("http://git.cafe/A/b/pull/4?tab=1", None).unwrap();
        assert_eq!(cafe.url, "https://git.cafe/a/b/pulls/4");
        for input in [
            "",
            "0",
            "#",
            "ftp://github.com/a/b/pull/1",
            "https://github.com/a/pull/1",
            "nope",
        ] {
            assert_eq!(resolve(input, None), Err(Refusal::Unreadable), "{input}");
        }
    }

    #[test]
    fn a_number_belongs_to_the_project_repository() {
        let home = |provider: &str, key: &str, remote: &str| {
            Home::read(
                &json!({"provider":provider,"canonicalKey":key,"displayName":"Acme/Web",
                "locator":{"remoteUrl":remote}}),
            )
        };
        let url =
            |input: &str, home: Option<Home>| resolve(input, home.as_ref()).map(|link| link.url);
        assert_eq!(url("#42", None), Err(Refusal::NoRepository));
        assert_eq!(
            url("42", home("mystery", "code.example.com/acme/web", "")),
            Err(Refusal::NoAddress)
        );
        for (provider, key, remote, expected) in [
            (
                "github",
                "github.com/acme/web",
                "git@github.com:Acme/Web.git",
                "https://github.com/Acme/Web/pull/42",
            ),
            (
                "gitlab",
                "altssh.gitlab.com/acme/web",
                "ssh://git@altssh.gitlab.com:443/acme/web",
                "https://gitlab.com/Acme/Web/-/merge_requests/42",
            ),
            (
                "forgejo",
                "forge.example.com/acme/web",
                "http://forge.example.com:3000/acme/web",
                "http://forge.example.com:3000/Acme/Web/pulls/42",
            ),
        ] {
            assert_eq!(
                url("gh pr checkout #42", home(provider, key, remote)).as_deref(),
                Ok(expected)
            );
        }
    }
}
