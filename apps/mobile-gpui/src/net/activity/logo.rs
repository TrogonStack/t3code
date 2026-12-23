//! The logo of the website, app or integration behind a tool call.
use crate::net::media::Asset;
use serde_json::Value;
use url::Url;

/// Where to load a picture from in each appearance.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Logo {
    pub light: String,
    pub dark: String,
}

/// The integration that a tool belongs to.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Origin {
    pub key: String,
    pub logo: Option<Logo>,
}

fn text(value: &Value, most: usize) -> Option<&str> {
    let text = value.as_str()?.trim();
    (!text.is_empty() && text.encode_utf16().count() <= most).then_some(text)
}

fn address(value: &Value, data: bool) -> Option<Url> {
    let url = Url::parse(text(value, 4096)?).ok()?;
    (matches!(url.scheme(), "http" | "https") || data && url.scheme() == "data").then_some(url)
}

impl Logo {
    fn read(icon: &Value) -> Option<Self> {
        let image = |name: &str| address(&icon[name], true).map(String::from);
        match icon["_tag"].as_str()? {
            "website" => {
                let page = address(&icon["pageUrl"], false)?;
                let own = page.join("/favicon.ico").ok().map(String::from);
                let known = |file: &str| {
                    (page.host_str() == Some("github.com"))
                        .then(|| format!("https://github.githubassets.com/favicons/{file}.svg"))
                };
                let light = image("faviconUrl");
                Some(Self {
                    dark: image("faviconUrlDark")
                        .or_else(|| known("favicon-dark"))
                        .or_else(|| light.clone())
                        .or_else(|| own.clone())?,
                    light: light.or_else(|| known("favicon")).or(own)?,
                })
            }
            "themed-logo" => {
                let light = image("logoUrl")?;
                Some(Self {
                    dark: image("logoUrlDark").unwrap_or_else(|| light.clone()),
                    light,
                })
            }
            "native-app" => {
                let app = &icon["app"];
                let app = match app["_tag"].as_str()? {
                    "app-id" => Asset::App {
                        by_name: false,
                        app: text(&app["appId"], 512)
                            .filter(|id| {
                                id.bytes()
                                    .all(|b| b.is_ascii_alphanumeric() || b"._-".contains(&b))
                            })?
                            .to_owned(),
                    },
                    "display-name" => Asset::App {
                        by_name: true,
                        app: text(&app["displayName"], 160)?.to_owned(),
                    },
                    _ => return None,
                };
                let key = app.key();
                Some(Self {
                    light: key.clone(),
                    dark: key,
                })
            }
            _ => None,
        }
    }

    pub fn of(item: &Value) -> Option<Self> {
        Self::read(&item["toolIcon"])
    }
}

impl Origin {
    pub fn of(item: &Value) -> Option<Self> {
        let source = &item["toolSource"];
        text(&source["name"], 160)?;
        Some(Self {
            key: text(&source["key"], 512)?.to_owned(),
            logo: Logo::read(&source["icon"]),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn websites_fall_back_to_the_icon_of_their_page() {
        let read = |icon: Value| Logo::read(&icon).map(|logo| (logo.light, logo.dark));
        let pair = |light: &str, dark: &str| Some((light.to_owned(), dark.to_owned()));
        assert_eq!(
            read(json!({"_tag":"website","pageUrl":"https://example.com/docs?q=1"})),
            pair(
                "https://example.com/favicon.ico",
                "https://example.com/favicon.ico"
            )
        );
        assert_eq!(
            read(json!({"_tag":"website","pageUrl":"https://github.com/a/b",
                "faviconUrl":"https://github.com/own.png"})),
            pair(
                "https://github.com/own.png",
                "https://github.githubassets.com/favicons/favicon-dark.svg"
            )
        );
        assert_eq!(
            read(json!({"_tag":"website","pageUrl":"file:///etc/hosts"})),
            None
        );
        assert_eq!(
            read(json!({"_tag":"native-app","app":{"_tag":"app-id","appId":"../x"}})),
            None
        );
    }
}
