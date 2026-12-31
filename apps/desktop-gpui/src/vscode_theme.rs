use crate::settings_themes::{
    ThemeAppearance, ThemeDefinition, contrast_ratio as contrast, derive_palette,
    is_reserved_theme_id, parse_css_color, parse_css_color_alpha, parse_theme_file,
    relative_luminance as luminance, rgb_hex as hex, theme_id_from_name,
};
use serde_json::{Map, Value, json};

pub(crate) const MAX_TOKEN_RULES: usize = 2_000;

pub(crate) fn parse_jsonc(source: &str) -> Result<Value, String> {
    let source = source.trim_start_matches('\u{feff}').as_bytes();
    let mut clean = source.to_vec();
    let mut i = 0;
    let mut previous = None;
    while i < source.len() {
        match source[i] {
            b'"' => {
                i += 1;
                while i < source.len() {
                    if source[i] == b'"' {
                        break;
                    }
                    i += if source[i] == b'\\' { 2 } else { 1 };
                }
                previous = None;
            }
            b'/' if source.get(i + 1) == Some(&b'/') => {
                let end = source[i..]
                    .iter()
                    .position(|&b| matches!(b, b'\r' | b'\n'))
                    .map_or(source.len(), |end| i + end);
                clean[i..end].fill(b' ');
                i = end;
                continue;
            }
            b'/' if source.get(i + 1) == Some(&b'*') => {
                let end = source[i + 2..]
                    .windows(2)
                    .position(|bytes| bytes == b"*/")
                    .ok_or("That theme file has an unfinished comment.")?
                    + i
                    + 4;
                clean[i..end].fill(b' ');
                i = end;
                continue;
            }
            b'}' | b']' => {
                if let Some((comma, true)) = previous {
                    clean[comma] = b' ';
                }
                previous = None;
            }
            byte if byte.is_ascii_whitespace() => {}
            byte => {
                let valid_trailing_comma = byte == b','
                    && previous.is_none_or(|(index, _)| {
                        !matches!(source[index], b',' | b'[' | b'{' | b':')
                    });
                previous = Some((i, valid_trailing_comma));
            }
        }
        i += 1;
    }
    serde_json::from_slice(&clean).map_err(|_| "That theme file is invalid JSON.".into())
}

pub(crate) fn is_vscode_theme(value: &Value) -> bool {
    value["version"] != 1
        && (value["tokenColors"].is_array()
            || value["colors"]
                .as_object()
                .is_some_and(|colors| colors.keys().any(|key| key.contains('.'))))
}

type Rgb = [f32; 3];
type Rgba = (Rgb, f32);

fn percent(value: &str) -> Option<f32> {
    let result = if let Some(value) = value.strip_suffix('%') {
        value.parse::<f32>().ok()? / 100.
    } else {
        value.parse().ok()?
    };
    result.is_finite().then_some(result)
}

fn vscode_color(value: &Value) -> Option<Rgba> {
    let value = value.as_str()?.trim();
    if value.len() > 128 {
        return None;
    }
    if let Some(body) = value
        .strip_prefix("color(")
        .and_then(|value| value.strip_suffix(')'))
    {
        let (channels, alpha) = match body.split_once('/') {
            Some((channels, alpha)) => (channels, percent(alpha.trim())?.clamp(0., 1.)),
            None => (body, 1.),
        };
        let mut fields = channels.split_whitespace();
        let space = fields.next()?;
        let rgb = [
            percent(fields.next()?)?,
            percent(fields.next()?)?,
            percent(fields.next()?)?,
        ];
        if fields.next().is_some() {
            return None;
        }
        return match space {
            "srgb" => Some((rgb, alpha)),
            "display-p3" => {
                let [r, g, b] = rgb.map(linear);
                let encode = |x: f32| {
                    let x = x.clamp(0., 1.);
                    if x <= 0.0031308 {
                        x * 12.92
                    } else {
                        1.055 * x.powf(1. / 2.4) - 0.055
                    }
                };
                Some((
                    [
                        1.2249402 * r - 0.22494018 * g,
                        -0.042056963 * r + 1.042057 * g,
                        -0.019637555 * r - 0.078636065 * g + 1.0982736 * b,
                    ]
                    .map(encode),
                    alpha,
                ))
            }
            _ => None,
        };
    }
    let hex = value.strip_prefix('#').unwrap_or(value);
    if !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    parse_css_color_alpha(&format!("#{hex}"))
}

fn linear(x: f32) -> f32 {
    if x <= 0.04045 {
        x / 12.92
    } else {
        ((x + 0.055) / 1.055).powf(2.4)
    }
}

fn flatten((color, alpha): Rgba, base: Rgb) -> Rgb {
    std::array::from_fn(|i| (color[i] * alpha + base[i] * (1. - alpha)).clamp(0., 1.))
}

fn humanize_theme_name(name: &str) -> String {
    let name = name.trim();
    if name.contains(char::is_whitespace) || !name.contains(['-', '_', '.']) {
        return name.to_owned();
    }
    name.split(['-', '_', '.'])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut chars = word.chars();
            let first = chars.next().expect("nonempty word");
            format!("{}{}", first.to_uppercase(), chars.as_str())
        })
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn truncate_theme_name(name: &str) -> String {
    name.chars()
        .scan(0, |length, ch| {
            *length += ch.len_utf16();
            (*length <= 48).then_some(ch)
        })
        .collect::<String>()
        .trim_end()
        .to_owned()
}

pub(crate) fn convert(value: &Value) -> Result<ThemeDefinition, String> {
    let workbench = &value["colors"];
    let pick = |keys: &[&str]| keys.iter().find_map(|&key| vscode_color(&workbench[key]));
    let (canvas, _) = pick(&["editor.background", "editorPane.background"])
        .ok_or("That VS Code theme has no editor.background color to build a palette from.")?;
    let canvas = canvas.map(|channel| channel.clamp(0., 1.));
    let appearance = match value["type"]
        .as_str()
        .map(str::to_ascii_lowercase)
        .as_deref()
    {
        Some("dark" | "hc-black") => ThemeAppearance::Dark,
        Some("light" | "hc-light") => ThemeAppearance::Light,
        _ if luminance(canvas) < 0.179 => ThemeAppearance::Dark,
        _ => ThemeAppearance::Light,
    };
    let over = |base, keys: &[&str]| pick(keys).map(|color| flatten(color, base));
    let on_canvas = |keys: &[&str]| over(canvas, keys);
    let raised = on_canvas(&["editorWidget.background", "dropdown.background"]);
    let stands_apart = |color, base| contrast(color, base) >= 1.1;
    let actionable =
        |color| stands_apart(color, canvas) && raised.is_none_or(|base| stands_apart(color, base));
    let standard = crate::settings_themes::default_colors(appearance);
    let standard_accent = parse_css_color(&standard["accent"]).expect("standard theme accent");
    let accent = [
        "focusBorder",
        "button.background",
        "textLink.foreground",
        "activityBarBadge.background",
        "progressBar.background",
        "badge.background",
    ]
    .into_iter()
    .filter_map(|key| on_canvas(&[key]))
    .chain([standard_accent, [1.; 3], [0.; 3]])
    .find(|&color| actionable(color))
    .unwrap_or(standard_accent);
    let mut colors = derive_palette(
        appearance,
        &hex(canvas),
        &hex(flatten((accent, 0.2), canvas)),
    );
    let fallback = |role: &str| parse_css_color(&colors[role]).expect("derived palette color");
    let raised = raised.unwrap_or_else(|| fallback("surfaceRaised"));
    let sidebar = on_canvas(&["sideBar.background", "activityBar.background"])
        .unwrap_or_else(|| fallback("sidebar"));
    let terminal = on_canvas(&["terminal.background", "panel.background"])
        .unwrap_or_else(|| fallback("terminalBackground"));
    let action = on_canvas(&["button.background"])
        .filter(|&color| stands_apart(color, canvas) && stands_apart(color, raised))
        .unwrap_or(accent);
    let input = ["input.background", "input.border"]
        .into_iter()
        .filter_map(|key| on_canvas(&[key]))
        .chain([
            fallback("input"),
            fallback("surfaceRaised"),
            parse_css_color(&standard["input"]).expect("standard input"),
            [0.; 3],
            [1.; 3],
        ])
        .find(|&color| stands_apart(color, canvas) && stands_apart(color, action))
        .unwrap_or([0.5; 3]);
    let readable = |base, role: &str, keys: &[&str]| {
        over(base, keys)
            .into_iter()
            .chain([fallback(role)])
            .find(|&color| contrast(color, base) >= 4.5)
            .unwrap_or(if luminance(base) < 0.179 {
                [1.; 3]
            } else {
                [0.; 3]
            })
    };
    let status = |role, keys: &[&str]| {
        let color = on_canvas(keys)
            .filter(|&color| stands_apart(color, canvas))
            .unwrap_or_else(|| fallback(role));
        let target = if luminance(canvas) < 0.179 {
            [1.; 3]
        } else {
            [0.; 3]
        };
        (0..=100)
            .map(|step| flatten((target, step as f32 / 100.), color))
            .find(|&color| contrast(color, canvas) >= 4.5)
            .unwrap_or(target)
    };
    let matches = on_canvas(&["editor.findMatchHighlightBackground"])
        .unwrap_or_else(|| fallback("searchMatchBackground"));
    let active_match = on_canvas(&["editor.findMatchBackground"])
        .unwrap_or_else(|| fallback("searchMatchActiveBackground"));
    let mut overrides = Map::new();
    let role_sources: &[(&str, Rgb, &[&str])] = &[
        ("surface", canvas, &["editorWidget.background"]),
        (
            "surfaceOverlay",
            canvas,
            &[
                "menu.background",
                "quickInput.background",
                "dropdown.background",
            ],
        ),
        (
            "border",
            canvas,
            &["panel.border", "editorGroup.border", "contrastBorder"],
        ),
        (
            "accentSurface",
            canvas,
            &["list.activeSelectionBackground", "list.hoverBackground"],
        ),
        ("codeBackground", canvas, &["textCodeBlock.background"]),
        ("sidebarBorder", sidebar, &["sideBar.border"]),
        ("sidebarRowHover", sidebar, &["list.hoverBackground"]),
        (
            "sidebarRowActive",
            sidebar,
            &["list.inactiveSelectionBackground", "list.hoverBackground"],
        ),
        (
            "sidebarRowSelected",
            sidebar,
            &["list.activeSelectionBackground"],
        ),
        (
            "terminalCursor",
            terminal,
            &["terminalCursor.foreground", "editorCursor.foreground"],
        ),
        (
            "terminalSelection",
            terminal,
            &["terminal.selectionBackground", "editor.selectionBackground"],
        ),
        (
            "terminalScrollbar",
            terminal,
            &["scrollbarSlider.background"],
        ),
    ];
    for &(role, base, keys) in role_sources {
        if let Some(color) = over(base, keys) {
            overrides.insert(role.into(), json!(hex(color)));
        }
    }
    for (role, color) in [
        ("canvas", canvas),
        ("surfaceRaised", raised),
        ("sidebar", sidebar),
        ("terminalBackground", terminal),
        ("accent", accent),
        ("focus", accent),
        ("messageAction", action),
        ("input", input),
        (
            "text",
            readable(canvas, "text", &["editor.foreground", "foreground"]),
        ),
        (
            "textMuted",
            readable(
                canvas,
                "textMuted",
                &["descriptionForeground", "disabledForeground"],
            ),
        ),
        (
            "placeholder",
            readable(raised, "placeholder", &["input.placeholderForeground"]),
        ),
        (
            "accentForeground",
            readable(accent, "accentForeground", &["button.foreground"]),
        ),
        (
            "messageActionForeground",
            readable(action, "messageActionForeground", &["button.foreground"]),
        ),
        (
            "sidebarForeground",
            readable(sidebar, "sidebarForeground", &["sideBar.foreground"]),
        ),
        (
            "terminalForeground",
            readable(terminal, "terminalForeground", &["terminal.foreground"]),
        ),
        (
            "error",
            status("error", &["editorError.foreground", "errorForeground"]),
        ),
        ("warning", status("warning", &["editorWarning.foreground"])),
        ("searchMatchBackground", matches),
        (
            "searchMatchForeground",
            readable(
                matches,
                "searchMatchForeground",
                &[
                    "editor.findMatchHighlightForeground",
                    "editor.foreground",
                    "foreground",
                ],
            ),
        ),
        ("searchMatchActiveBackground", active_match),
        (
            "searchMatchActiveForeground",
            readable(
                active_match,
                "searchMatchActiveForeground",
                &[
                    "editor.findMatchForeground",
                    "editor.foreground",
                    "foreground",
                ],
            ),
        ),
    ] {
        overrides.insert(role.into(), json!(hex(color)));
    }
    colors.extend(
        overrides
            .into_iter()
            .filter_map(|(role, value)| Some((role, value.as_str()?.to_owned()))),
    );
    let name = ["displayName", "name"]
        .into_iter()
        .filter_map(|key| value[key].as_str())
        .map(|name| truncate_theme_name(&humanize_theme_name(name)))
        .find(|name| !name.is_empty())
        .unwrap_or_else(|| "VS Code theme".into());
    let mut id = theme_id_from_name(&name);
    if is_reserved_theme_id(&id) || id == "default" {
        id.push_str("-vscode");
    }
    let mut file = json!({ "version": 1, "id": id, "name": name, "appearance": appearance.wire(), "colors": colors });
    if let Some(syntax) = token_styles(
        &value["tokenColors"],
        canvas,
        on_canvas(&["editor.foreground", "foreground"]),
    ) {
        file["syntax"] = json!({ (appearance.wire()): syntax });
    }
    parse_theme_file(&file)
}

type TokenRule<'a> = (Vec<&'a str>, &'a Map<String, Value>);

fn token_styles(value: &Value, canvas: Rgb, foreground: Option<Rgb>) -> Option<Map<String, Value>> {
    let rules: Vec<TokenRule<'_>> = value
        .as_array()?
        .iter()
        .take(MAX_TOKEN_RULES)
        .filter_map(|rule| {
            let settings = rule["settings"].as_object()?;
            let selectors: Vec<&str> = match &rule["scope"] {
                Value::String(value) => value.split(',').collect(),
                Value::Array(values) => values.iter().filter_map(Value::as_str).collect(),
                _ => Vec::new(),
            };
            let selectors = selectors
                .into_iter()
                .map(str::trim)
                .filter(|scope| {
                    scope
                        .as_bytes()
                        .first()
                        .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
                        && scope
                            .bytes()
                            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-'))
                })
                .collect();
            Some((selectors, settings))
        })
        .collect();
    let lookup = |scope: &str, key: &str| {
        rules
            .iter()
            .flat_map(|(selectors, settings)| {
                selectors.iter().filter_map(move |selector| {
                    (scope == *selector
                        || scope
                            .strip_prefix(*selector)
                            .is_some_and(|suffix| suffix.starts_with('.')))
                    .then(|| {
                        settings
                            .get(key)
                            .map(|value| (selector.split('.').count(), value))
                    })
                    .flatten()
                })
            })
            .max_by_key(|(specificity, _)| *specificity)
            .map(|(_, value)| value)
    };
    let mut result = Map::new();
    for &(token, scopes) in SYNTAX_SCOPES {
        for scope in scopes {
            let mut style = Map::new();
            if let Some(color) = lookup(scope, "foreground").and_then(vscode_color) {
                style.insert("color".into(), json!(hex(flatten(color, canvas))));
            }
            if let Some(font) = lookup(scope, "fontStyle").and_then(Value::as_str) {
                if font.is_empty() {
                    style.insert("font_style".into(), json!("normal"));
                    style.insert("font_weight".into(), json!(400));
                }
                for word in font.split_whitespace() {
                    match word {
                        "italic" => {
                            style.insert("font_style".into(), json!("italic"));
                        }
                        "bold" => {
                            style.insert("font_weight".into(), json!(700));
                        }
                        _ => {}
                    }
                }
            }
            if !style.is_empty() {
                result.insert(token.into(), Value::Object(style));
                break;
            }
        }
    }
    if result.is_empty() {
        return None;
    }
    if let Some(foreground) = foreground {
        result.insert("foreground".into(), json!({ "color": hex(foreground) }));
    }
    Some(result)
}

const SYNTAX_SCOPES: &[(&str, &[&str])] = &[
    ("comment", &["comment"]),
    ("string", &["string"]),
    ("string.escape", &["constant.character.escape"]),
    ("string.regex", &["string.regexp"]),
    ("number", &["constant.numeric"]),
    (
        "boolean",
        &["constant.language.boolean", "constant.language"],
    ),
    ("constant", &["variable.other.constant", "constant"]),
    ("keyword", &["keyword.control", "keyword", "storage"]),
    ("keyword.declaration", &["storage.type", "storage"]),
    ("keyword.import", &["keyword.control.import"]),
    ("operator", &["keyword.operator"]),
    ("function", &["entity.name.function", "support.function"]),
    (
        "type",
        &["entity.name.type", "entity.name.class", "support.type"],
    ),
    ("variable", &["variable.other.readwrite", "variable"]),
    ("variable.parameter", &["variable.parameter"]),
    ("variable.special", &["variable.language"]),
    (
        "property",
        &["variable.other.property", "support.type.property-name"],
    ),
    ("punctuation", &["punctuation"]),
    ("tag", &["entity.name.tag"]),
    ("attribute", &["entity.other.attribute-name"]),
    ("namespace", &["entity.name.namespace"]),
    ("title", &["markup.heading"]),
    ("emphasis", &["markup.italic"]),
    ("emphasis.strong", &["markup.bold"]),
    ("link_uri", &["markup.underline.link"]),
    ("text.literal", &["markup.inline.raw"]),
    ("diff.plus", &["markup.inserted"]),
    ("diff.minus", &["markup.deleted"]),
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vscode_theme_jsonc_preserves_colors_and_specific_token_styles() {
        let value = parse_jsonc(r##"{
            "name": "cedar-night",
            "type": "dark",
            // Match the web's contrast fallback when the accent matches the canvas.
            "colors": {
                "editor.background": "#172838",
                "editor.foreground": "#172838",
                "focusBorder": "#172838",
                "button.background": "#aaccff",
                "terminal.selectionBackground": "#ffffff80",
            },
            "tokenColors": [
                {"scope": "constant.numeric", "settings": {"foreground":"#eeaa44", "fontStyle":"italic"}},
                {"scope": "constant", "settings": {"foreground":"#999999"}},
                {"scope": "constant.numeric", "settings": {"fontStyle":""}},
            ],
            "description": "https://example.com/* preserve */"
        }"##).unwrap();
        assert!(is_vscode_theme(&value));
        assert_eq!(value["description"], "https://example.com/* preserve */");
        let theme = convert(&value).unwrap();
        assert_eq!(theme.label, "Cedar Night");
        assert_eq!(theme.appearance, ThemeAppearance::Dark);
        assert_eq!(
            hex(parse_css_color(&theme.colors["accent"]).unwrap()),
            "#aaccff"
        );
        assert_eq!(
            hex(parse_css_color(&theme.colors["terminalSelection"]).unwrap()),
            "#8b949c"
        );
        assert!(
            contrast(
                parse_css_color(&theme.colors["text"]).unwrap(),
                parse_css_color(&theme.colors["canvas"]).unwrap()
            ) >= 4.5
        );
        let syntax = theme.syntax.unwrap();
        assert_eq!(syntax["dark"]["number"]["color"], "#eeaa44");
        assert_eq!(syntax["dark"]["number"]["font_style"], "normal");
        assert!(parse_jsonc("{,}").is_err());
        assert!(parse_jsonc(r#"{"x":1/*}"#).is_err());
    }
}
