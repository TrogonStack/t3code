//! The custom theme library behind Appearance > Themes. The web stores these in
//! `localStorage["t3code:themes:v1"]`; the native app keeps the same JSON array in
//! `custom-themes.json` beside `client-settings.json` so a theme installed here can be exported
//! and imported there. `parse_theme_file` mirrors `themePalette.ts`'s `ThemeFile` contract and
//! `parse_stored_theme` its lenient storage reader.

use crate::settings_appearance::{
    OrbPalette, Paint, ThemeId, WireRoles, mix_oklab, oklab_to_srgb, oklch_to_srgb, srgb_to_oklab,
};
use serde_json::{Map, Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::PathBuf;

pub const FILE: &str = "custom-themes.json";
pub const THEME_FILE_VERSION: u64 = 1;
pub const MAX_THEME_FILE_BYTES: usize = 256 * 1024;
pub const THEME_CSS_MAX_LENGTH: usize = 100_000;

/// `THEME_COLOR_ROLES` in `packages/shared/src/themePalettes.ts`.
pub const THEME_COLOR_ROLES: &[&str] = &[
    "canvas",
    "chrome",
    "toolbar",
    "toolbarForeground",
    "toolbarBorder",
    "toolbarControl",
    "toolbarControlForeground",
    "toolbarControlHover",
    "surface",
    "surfaceRaised",
    "surfaceOverlay",
    "text",
    "textMuted",
    "border",
    "input",
    "focus",
    "accent",
    "accentForeground",
    "secondary",
    "secondaryForeground",
    "muted",
    "mutedForeground",
    "placeholder",
    "secondaryLabel",
    "iconMuted",
    "error",
    "errorForeground",
    "errorSurface",
    "warning",
    "warningForeground",
    "warningSurface",
    "update",
    "updateForeground",
    "updateSurface",
    "accentSurface",
    "accentSurfaceForeground",
    "messageSurface",
    "messageForeground",
    "messageAction",
    "messageActionForeground",
    "messageActionHover",
    "codeBackground",
    "codeForeground",
    "searchMatchBackground",
    "searchMatchForeground",
    "searchMatchActiveBackground",
    "searchMatchActiveForeground",
    "sidebar",
    "sidebarForeground",
    "sidebarMutedForeground",
    "sidebarControlSurface",
    "sidebarRowHover",
    "sidebarRowActive",
    "sidebarRowSelected",
    "sidebarBorder",
    "terminalBackground",
    "terminalForeground",
    "terminalCursor",
    "terminalSelection",
    "terminalScrollbar",
    "terminalScrollbarHover",
];

const RESERVED_IDS: &[&str] = &[
    "system",
    "light",
    "dark",
    "t3-chat",
    "grove",
    "ocean",
    "ember",
    "iris",
    "t3-chat-dark",
    "t3-grove",
    "t3-ocean",
    "t3-ember",
    "t3-iris",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ThemeAppearance {
    Light,
    Dark,
}

impl ThemeAppearance {
    pub const ALL: [Self; 2] = [Self::Light, Self::Dark];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        match value {
            "light" => Some(Self::Light),
            "dark" => Some(Self::Dark),
            _ => None,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeCollection {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeDefinition {
    pub id: String,
    pub label: String,
    pub appearance: ThemeAppearance,
    pub colors: BTreeMap<String, String>,
    pub variants: BTreeMap<ThemeAppearance, BTreeMap<String, String>>,
    pub syntax: Option<Value>,
    pub collection: Option<ThemeCollection>,
    pub managed: bool,
    pub css: Option<String>,
}

impl ThemeDefinition {
    pub fn colors_for(&self, appearance: ThemeAppearance) -> Option<&BTreeMap<String, String>> {
        if self.appearance == appearance {
            Some(&self.colors)
        } else {
            self.variants.get(&appearance)
        }
    }

    pub fn modes(&self) -> Vec<ThemeAppearance> {
        ThemeAppearance::ALL
            .into_iter()
            .filter(|mode| self.colors_for(*mode).is_some())
            .collect()
    }

    /// The stored shape: a `ThemeDefinition`, not a versioned `ThemeFile`.
    pub fn to_stored_value(&self) -> Value {
        let mut map = Map::new();
        map.insert("id".into(), json!(self.id));
        map.insert("label".into(), json!(self.label));
        map.insert("appearance".into(), json!(self.appearance.wire()));
        map.insert("colors".into(), colors_json(&self.colors));
        if !self.variants.is_empty() {
            let mut variants = Map::new();
            for (appearance, colors) in &self.variants {
                variants.insert(appearance.wire().into(), colors_json(colors));
            }
            map.insert("variants".into(), Value::Object(variants));
        }
        if let Some(syntax) = &self.syntax {
            map.insert("syntax".into(), syntax.clone());
        }
        if let Some(collection) = &self.collection {
            map.insert(
                "collection".into(),
                json!({ "id": collection.id, "label": collection.label }),
            );
        }
        if self.managed {
            map.insert("managed".into(), json!(true));
        }
        if let Some(css) = &self.css {
            map.insert("css".into(), json!(css));
        }
        Value::Object(map)
    }

    /// A built-in card as a theme definition. The app has the preview roles for these themes
    /// already, so a duplicate starts from the same canvas, accent and surfaces.
    pub fn builtin(id: ThemeId) -> Self {
        let mut theme = Self {
            id: id.wire().to_owned(),
            label: id.label().to_owned(),
            appearance: ThemeAppearance::Light,
            colors: default_colors(ThemeAppearance::Light),
            variants: BTreeMap::from([(
                ThemeAppearance::Dark,
                default_colors(ThemeAppearance::Dark),
            )]),
            syntax: None,
            collection: None,
            managed: false,
            css: None,
        };
        for appearance in ThemeAppearance::ALL {
            let roles = id.roles(appearance == ThemeAppearance::Dark);
            let orb = id.orb(appearance == ThemeAppearance::Dark);
            let colors = if appearance == ThemeAppearance::Light {
                &mut theme.colors
            } else {
                theme.variants.get_mut(&appearance).expect("dark variant")
            };
            colors.insert("canvas".into(), paint_hex(orb.canvas));
            colors.insert("accent".into(), paint_hex(orb.accent));
            colors.insert("messageAction".into(), paint_hex(orb.action));
            colors.insert("sidebar".into(), paint_hex(roles.sidebar));
            colors.insert("surface".into(), paint_hex(roles.surface));
            colors.insert("accentSurface".into(), paint_hex(roles.accent_surface));
            colors.insert("messageSurface".into(), paint_hex(roles.message_surface));
        }
        canonicalize_theme(&mut theme);
        theme
    }

    pub fn orb(&self, appearance: ThemeAppearance) -> OrbPalette {
        let colors = self.colors_for(appearance);
        let color = |role: &str, fallback: Paint| {
            colors
                .and_then(|colors| colors.get(role))
                .and_then(|value| paint(value))
                .unwrap_or(fallback)
        };
        let (canvas, accent, action) = match appearance {
            ThemeAppearance::Light => (
                Paint::Hex(0xfcfcfc),
                Paint::Hex(0xf4f4f5),
                Paint::Hex(0x4f46e5),
            ),
            ThemeAppearance::Dark => (
                Paint::Hex(0x0a0a0a),
                Paint::Hex(0x1c1c1f),
                Paint::Hex(0x8b9cff),
            ),
        };
        OrbPalette {
            canvas: color("canvas", canvas),
            accent: color("accent", accent),
            action: color("messageAction", action),
        }
    }

    pub fn wire_roles(&self, appearance: ThemeAppearance) -> WireRoles {
        let colors = self.colors_for(appearance);
        let color = |role: &str, fallback: Paint| {
            colors
                .and_then(|colors| colors.get(role))
                .and_then(|value| paint(value))
                .unwrap_or(fallback)
        };
        let (sidebar, surface, accent_surface, message_surface) = match appearance {
            ThemeAppearance::Light => (
                Paint::Hex(0xfafafa),
                Paint::Hex(0xffffff),
                Paint::Hex(0xf4f4f5),
                Paint::Hex(0xe4e4e7),
            ),
            ThemeAppearance::Dark => (
                Paint::Hex(0x0f0f10),
                Paint::Hex(0x121212),
                Paint::Hex(0x27272a),
                Paint::Hex(0x27272a),
            ),
        };
        WireRoles {
            sidebar: color("sidebar", sidebar),
            surface: color("surface", surface),
            accent_surface: color("accentSurface", accent_surface),
            message_surface: color("messageSurface", message_surface),
        }
    }
}

fn paint_hex(paint: Paint) -> String {
    let [r, g, b] = paint.rgb();
    let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    format!("#{:02x}{:02x}{:02x}", byte(r), byte(g), byte(b))
}

fn colors_json(colors: &BTreeMap<String, String>) -> Value {
    Value::Object(
        colors
            .iter()
            .map(|(role, color)| (role.clone(), json!(color)))
            .collect(),
    )
}

pub fn is_theme_color_role(role: &str) -> bool {
    THEME_COLOR_ROLES.contains(&role)
}

pub fn is_valid_theme_id(id: &str) -> bool {
    let bytes = id.as_bytes();
    !bytes.is_empty()
        && bytes.len() <= 48
        && bytes[0].is_ascii_lowercase() | bytes[0].is_ascii_digit()
        && bytes
            .iter()
            .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || *byte == b'-')
}

pub fn is_reserved_theme_id(id: &str) -> bool {
    RESERVED_IDS.contains(&id) || ThemeId::ALL.iter().any(|theme| theme.wire() == id)
}

pub fn is_theme_label(label: &str) -> bool {
    let trimmed = label.trim();
    !trimmed.is_empty() && trimmed.chars().count() <= 48
}

pub fn is_theme_collection_id(id: &str) -> bool {
    let mut chars = id.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    (first.is_ascii_alphanumeric())
        && id.len() <= 128
        && chars.all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | ':' | '-'))
}

/// `themeIdFromName`: lowercase, non-alphanumerics become hyphens, then trim and cap at 48.
pub fn theme_id_from_name(name: &str) -> String {
    let label = name.trim().to_lowercase();
    let mut slug = String::new();
    let mut dash = false;
    for character in label.chars() {
        if character.is_ascii_alphanumeric() {
            slug.push(character);
            dash = false;
        } else if !dash {
            slug.push('-');
            dash = true;
        }
    }
    let slug = slug.trim_matches('-').chars().take(48).collect::<String>();
    let slug = slug.trim_end_matches('-').to_owned();
    if !slug.is_empty() || label.is_empty() {
        return if slug.is_empty() {
            "custom-theme".into()
        } else {
            slug
        };
    }
    let mut hash = 2_166_136_261u32;
    for unit in label.encode_utf16() {
        hash ^= u32::from(unit);
        hash = hash.wrapping_mul(16_777_619);
    }
    format!("theme-{}", radix36(hash))
}

fn radix36(mut value: u32) -> String {
    const DIGITS: &[u8] = b"0123456789abcdefghijklmnopqrstuvwxyz";
    if value == 0 {
        return "0".into();
    }
    let mut out = Vec::new();
    while value > 0 {
        out.push(DIGITS[(value % 36) as usize] as char);
        value /= 36;
    }
    out.iter().rev().collect()
}

pub fn parse_theme_file(value: &Value) -> Result<ThemeDefinition, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "Theme files must contain a JSON object.".to_owned())?;
    if object.get("version").and_then(Value::as_u64) != Some(THEME_FILE_VERSION) {
        return Err(format!(
            "This theme file uses an unsupported version. Expected {THEME_FILE_VERSION}."
        ));
    }
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .filter(|name| is_theme_label(name))
        .ok_or_else(|| "Theme files need a name (48 characters or fewer).".to_owned())?;
    let appearance = object
        .get("appearance")
        .and_then(Value::as_str)
        .and_then(ThemeAppearance::from_wire)
        .ok_or_else(|| "Theme files need an appearance of \"light\" or \"dark\".".to_owned())?;
    let raw_colors = object
        .get("colors")
        .and_then(Value::as_object)
        .ok_or_else(|| "Theme files need a colors object.".to_owned())?;
    let id = match object.get("id") {
        None | Some(Value::Null) => theme_id_from_name(name),
        Some(Value::String(id)) if is_valid_theme_id(id) => id.clone(),
        Some(_) => {
            return Err(
                "Theme ids may only contain lowercase letters, numbers, and hyphens.".into(),
            );
        }
    };
    if is_reserved_theme_id(&id) {
        return Err(format!("The theme id \"{id}\" is reserved."));
    }
    let overrides = parse_theme_color_overrides(raw_colors)?;
    let collection = match object.get("collection") {
        None | Some(Value::Null) => None,
        Some(value) => Some(
            parse_theme_collection(value)
                .ok_or_else(|| "Theme collections need a valid id and label.".to_owned())?,
        ),
    };
    if let Some(css) = object.get("css") {
        let css = css
            .as_str()
            .filter(|css| css.chars().count() <= THEME_CSS_MAX_LENGTH)
            .ok_or_else(|| {
                format!("Theme CSS must be text of {THEME_CSS_MAX_LENGTH} characters or fewer.")
            })?;
        let _ = css;
    }
    let mut colors = match (
        object.get("canvas").and_then(Value::as_str),
        object.get("accent").and_then(Value::as_str),
    ) {
        (Some(canvas), Some(accent)) => {
            let canvas = parse_theme_seed_color("canvas", canvas)?;
            let accent = parse_theme_seed_color("accent", accent)?;
            derive_palette(appearance, &canvas, &accent)
        }
        _ => default_colors(appearance),
    };
    colors.extend(overrides);
    let mut variants = BTreeMap::new();
    if let Some(raw_variants) = object.get("variants") {
        let raw_variants = raw_variants
            .as_object()
            .ok_or_else(|| "Theme variants must be an object.".to_owned())?;
        for (raw_appearance, raw_variant) in raw_variants {
            let variant_appearance =
                ThemeAppearance::from_wire(raw_appearance).ok_or_else(|| {
                    "Theme variants may only be named \"light\" or \"dark\".".to_owned()
                })?;
            if variant_appearance == appearance {
                return Err(format!(
                    "Theme variants must not repeat the base appearance \"{}\".",
                    appearance.wire()
                ));
            }
            let variant_colors = raw_variant
                .as_object()
                .ok_or_else(|| "Theme colors must be objects.".to_owned())?;
            let mut colors = default_colors(variant_appearance);
            colors.extend(parse_theme_color_overrides(variant_colors)?);
            variants.insert(variant_appearance, colors);
        }
    }
    let mut theme = ThemeDefinition {
        id,
        label: name.trim().to_owned(),
        appearance,
        colors,
        variants,
        syntax: object.get("syntax").and_then(parse_theme_syntax),
        collection,
        managed: object.get("managed").and_then(Value::as_bool) == Some(true),
        css: object
            .get("css")
            .and_then(Value::as_str)
            .filter(|css| !css.is_empty())
            .map(str::to_owned),
    };
    canonicalize_theme(&mut theme);
    Ok(theme)
}

/// `EnvironmentThemeFile` (`packages/contracts/src/server.ts`): the publish contract used by
/// `t3 theme` and the server's environment theme stream. It differs from a `ThemeFile`: `version`
/// is optional, `canvas`/`accent` may seed a derived palette, and color roles are open.
pub fn parse_environment_theme_file(value: &Value) -> Result<ThemeDefinition, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "Theme files must contain a JSON object.".to_owned())?;
    if let Some(version) = object.get("version")
        && version.as_u64() != Some(1)
    {
        return Err("This theme file uses an unsupported version. Expected 1.".into());
    }
    let name = object
        .get("name")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|name| !name.is_empty() && name.chars().count() <= 48)
        .ok_or_else(|| "Theme files need a name (48 characters or fewer).".to_owned())?;
    let appearance = object
        .get("appearance")
        .and_then(Value::as_str)
        .and_then(ThemeAppearance::from_wire)
        .ok_or_else(|| "Theme files need an appearance of \"light\" or \"dark\".".to_owned())?;
    let canvas = object
        .get("canvas")
        .map(|value| {
            value
                .as_str()
                .filter(|color| is_environment_hex(color))
                .map(str::to_owned)
                .ok_or_else(|| "The theme's \"canvas\" must be a hex color.".to_owned())
        })
        .transpose()?;
    let accent = object
        .get("accent")
        .map(|value| {
            value
                .as_str()
                .filter(|color| is_environment_hex(color))
                .map(str::to_owned)
                .ok_or_else(|| "The theme's \"accent\" must be a hex color.".to_owned())
        })
        .transpose()?;
    let mut colors = match (&canvas, &accent) {
        (Some(canvas), Some(accent)) => derive_palette(appearance, canvas, accent),
        _ => default_colors(appearance),
    };
    if let Some(value) = object.get("colors") {
        colors.extend(parse_environment_colors(value)?);
    }
    let has_colors = object
        .get("colors")
        .and_then(Value::as_object)
        .is_some_and(|colors| !colors.is_empty());
    if (canvas.is_none() || accent.is_none()) && !has_colors {
        return Err("Add at least one color role to the theme file.".into());
    }
    let mut variants = BTreeMap::new();
    if let Some(value) = object.get("variants") {
        let raw_variants = value
            .as_object()
            .ok_or_else(|| "Theme variants must be an object.".to_owned())?;
        for (raw_appearance, raw_variant) in raw_variants {
            let variant_appearance =
                ThemeAppearance::from_wire(raw_appearance).ok_or_else(|| {
                    "Theme variants may only be named \"light\" or \"dark\".".to_owned()
                })?;
            if variant_appearance == appearance {
                continue;
            }
            let mut colors = default_colors(variant_appearance);
            colors.extend(parse_environment_colors(raw_variant)?);
            variants.insert(variant_appearance, colors);
        }
    }
    if let Some(css) = object.get("css")
        && css
            .as_str()
            .is_none_or(|css| css.chars().count() > THEME_CSS_MAX_LENGTH)
    {
        return Err(format!(
            "Theme CSS must be text of {THEME_CSS_MAX_LENGTH} characters or fewer."
        ));
    }
    let mut theme = ThemeDefinition {
        id: theme_id_from_name(name),
        label: name.to_owned(),
        appearance,
        colors,
        variants,
        syntax: None,
        collection: None,
        managed: false,
        css: object
            .get("css")
            .and_then(Value::as_str)
            .filter(|css| !css.is_empty())
            .map(str::to_owned),
    };
    canonicalize_theme(&mut theme);
    Ok(theme)
}

/// The streamed `EnvironmentTheme` adds the id the file itself does not carry.
#[cfg(test)]
pub fn parse_environment_theme(value: &Value) -> Result<ThemeDefinition, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "Environment themes must be objects.".to_owned())?;
    let id = object
        .get("id")
        .and_then(Value::as_str)
        .filter(|id| is_valid_theme_id(id) && !matches!(*id, "system" | "light" | "dark"))
        .ok_or_else(|| "Environment themes need a valid id.".to_owned())?;
    let mut theme = parse_environment_theme_file(value)?;
    theme.id = id.to_owned();
    Ok(theme)
}

fn is_environment_hex(value: &str) -> bool {
    let Some(hex) = value.strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 3 | 6) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_environment_colors(value: &Value) -> Result<BTreeMap<String, String>, String> {
    let object = value
        .as_object()
        .ok_or_else(|| "Theme colors must be objects.".to_owned())?;
    let mut colors = BTreeMap::new();
    for (role, color) in object {
        let role_ok = role.len() <= 64
            && role
                .chars()
                .next()
                .is_some_and(|first| first.is_ascii_alphabetic())
            && role.chars().all(|c| c.is_ascii_alphanumeric());
        let color = color
            .as_str()
            .map(str::trim)
            .filter(|color| !color.is_empty() && color.chars().count() <= 64)
            .ok_or_else(|| "Environment theme colors must be non-empty strings.".to_owned())?;
        if !role_ok {
            return Err(format!(
                "\"{role}\" is not a valid environment theme color role."
            ));
        }
        colors.insert(
            role.clone(),
            canonical_theme_color(color).unwrap_or_else(|| color.to_owned()),
        );
    }
    Ok(colors)
}

fn parse_theme_seed_color(name: &str, value: &str) -> Result<String, String> {
    parse_css_color(value)
        .map(|_| value.trim().to_owned())
        .ok_or_else(|| format!("The theme's \"{name}\" must be a literal CSS color."))
}

fn parse_theme_color_overrides(
    value: &Map<String, Value>,
) -> Result<BTreeMap<String, String>, String> {
    let mut overrides = BTreeMap::new();
    for (role, color) in value {
        if !is_theme_color_role(role) {
            return Err(format!("\"{role}\" is not a supported theme color role."));
        }
        let canonical = color
            .as_str()
            .and_then(canonical_theme_color)
            .ok_or_else(|| {
                format!(
                    "The color for \"{role}\" must be a literal CSS color such as oklch(0.62 0.2 280)."
                )
            })?;
        overrides.insert(role.clone(), canonical);
    }
    if overrides.is_empty() {
        return Err("Add at least one color role to the theme file.".into());
    }
    Ok(overrides)
}

fn parse_theme_collection(value: &Value) -> Option<ThemeCollection> {
    let object = value.as_object()?;
    let id = object.get("id")?.as_str()?;
    let label = object.get("label")?.as_str()?;
    (is_theme_collection_id(id) && is_theme_label(label)).then(|| ThemeCollection {
        id: id.to_owned(),
        label: label.trim().to_owned(),
    })
}

fn parse_theme_syntax(value: &Value) -> Option<Value> {
    let object = value.as_object()?;
    let mut syntax = Map::new();
    for appearance in ThemeAppearance::ALL {
        let Some(styles) = object.get(appearance.wire()).and_then(Value::as_object) else {
            continue;
        };
        let mut parsed = Map::new();
        for (token, style) in styles {
            let Some(style) = style.as_object() else {
                continue;
            };
            let mut entry = Map::new();
            if let Some(color) = style.get("color").and_then(Value::as_str)
                && is_hex6_or_8(color)
            {
                entry.insert("color".into(), json!(color));
            }
            if let Some(font_style) = style.get("font_style").and_then(Value::as_str)
                && matches!(font_style, "italic" | "normal")
            {
                entry.insert("font_style".into(), json!(font_style));
            }
            if let Some(font_weight) = style.get("font_weight").and_then(Value::as_u64)
                && matches!(font_weight, 400 | 700)
            {
                entry.insert("font_weight".into(), json!(font_weight));
            }
            if !entry.is_empty() {
                parsed.insert(token.clone(), Value::Object(entry));
            }
        }
        if !parsed.is_empty() {
            syntax.insert(appearance.wire().into(), Value::Object(parsed));
        }
    }
    (!syntax.is_empty()).then(|| Value::Object(syntax))
}

/// The storage reader is deliberately lenient like the web one: an invalid entry is dropped
/// rather than taking the whole library with it.
fn parse_stored_theme(value: &Value) -> Option<ThemeDefinition> {
    let object = value.as_object()?;
    let id = object.get("id")?.as_str()?;
    if !is_valid_theme_id(id) || is_reserved_theme_id(id) {
        return None;
    }
    let label = object.get("label")?.as_str()?;
    if !is_theme_label(label) {
        return None;
    }
    let appearance = object
        .get("appearance")
        .and_then(Value::as_str)
        .and_then(ThemeAppearance::from_wire)?;
    let stored_colors = object.get("colors")?.as_object()?;
    let mut colors = default_colors(appearance);
    colors.extend(lenient_theme_color_overrides(stored_colors));
    let mut variants = BTreeMap::new();
    if let Some(raw_variants) = object.get("variants") {
        let raw_variants = raw_variants.as_object()?;
        for (raw_appearance, raw_variant) in raw_variants {
            let variant_appearance = ThemeAppearance::from_wire(raw_appearance)?;
            if variant_appearance == appearance {
                continue;
            }
            let raw_variant = raw_variant.as_object()?;
            let mut colors = default_colors(variant_appearance);
            colors.extend(lenient_theme_color_overrides(raw_variant));
            variants.insert(variant_appearance, colors);
        }
    }
    let mut theme = ThemeDefinition {
        id: id.to_owned(),
        label: label.trim().to_owned(),
        appearance,
        colors,
        variants,
        syntax: object.get("syntax").and_then(parse_theme_syntax),
        collection: object.get("collection").and_then(parse_theme_collection),
        managed: object.get("managed").and_then(Value::as_bool) == Some(true),
        css: object
            .get("css")
            .and_then(Value::as_str)
            .filter(|css| !css.is_empty() && css.chars().count() <= THEME_CSS_MAX_LENGTH)
            .map(str::to_owned),
    };
    canonicalize_theme(&mut theme);
    Some(theme)
}

fn lenient_theme_color_overrides(value: &Map<String, Value>) -> BTreeMap<String, String> {
    value
        .iter()
        .filter(|(role, _)| is_theme_color_role(role))
        .filter_map(|(role, color)| {
            let canonical = color.as_str().and_then(canonical_theme_color)?;
            Some((role.clone(), canonical))
        })
        .collect()
}

fn canonicalize_colors(colors: &mut BTreeMap<String, String>) {
    for color in colors.values_mut() {
        if let Some(canonical) = canonical_theme_color(color) {
            *color = canonical;
        }
    }
}

fn canonicalize_theme(theme: &mut ThemeDefinition) {
    canonicalize_colors(&mut theme.colors);
    for colors in theme.variants.values_mut() {
        canonicalize_colors(colors);
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeLibrary {
    pub stored: Vec<Value>,
    pub themes: Vec<ThemeDefinition>,
    /// False when the on-disk library could not be parsed; writes must not replace it.
    pub writable: bool,
}

impl Default for ThemeLibrary {
    fn default() -> Self {
        Self {
            stored: Vec::new(),
            themes: Vec::new(),
            writable: true,
        }
    }
}

impl ThemeLibrary {
    pub fn path() -> Option<PathBuf> {
        crate::settings::DeviceSettings::path().map(|path| path.with_file_name(FILE))
    }

    pub fn parse(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let stored = value.as_array()?.clone();
        let mut themes = Vec::new();
        for value in &stored {
            if let Some(theme) = parse_stored_theme(value)
                && !themes
                    .iter()
                    .any(|existing: &ThemeDefinition| existing.id == theme.id)
            {
                themes.push(theme);
            }
        }
        Some(Self {
            stored,
            themes,
            writable: true,
        })
    }

    pub fn to_json(&self) -> String {
        Value::Array(self.stored.clone()).to_string()
    }

    pub fn load() -> Self {
        let Some(path) = Self::path() else {
            return Self {
                writable: true,
                ..Self::default()
            };
        };
        match std::fs::read_to_string(path) {
            Ok(text) => Self::parse(&text).unwrap_or(Self {
                writable: false,
                ..Self::default()
            }),
            Err(_) => Self {
                writable: true,
                ..Self::default()
            },
        }
    }

    pub fn save(&self) {
        if !self.writable {
            return;
        }
        if let Some(path) = Self::path() {
            let _ = std::fs::write(path, self.to_json());
        }
    }

    pub fn find(&self, id: &str) -> Option<&ThemeDefinition> {
        self.themes.iter().find(|theme| theme.id == id)
    }

    pub fn contains(&self, id: &str) -> bool {
        self.find(id).is_some()
    }

    pub fn install(&mut self, mut theme: ThemeDefinition) -> Result<ThemeDefinition, String> {
        if !self.writable {
            return Err(
                "The theme library could not be read. Fix custom-themes.json and try again.".into(),
            );
        }
        if is_reserved_theme_id(&theme.id) {
            return Err(format!("The theme id \"{}\" is reserved.", theme.id));
        }
        if self.contains(&theme.id) {
            return Err(format!(
                "A theme named \"{}\" is already installed.",
                theme.label
            ));
        }
        canonicalize_theme(&mut theme);
        self.stored.push(theme.to_stored_value());
        self.themes.push(theme.clone());
        Ok(theme)
    }

    pub fn update(&mut self, mut theme: ThemeDefinition) -> Result<ThemeDefinition, String> {
        if !self.writable {
            return Err(
                "The theme library could not be read. Fix custom-themes.json and try again.".into(),
            );
        }
        if is_reserved_theme_id(&theme.id) {
            return Err(format!("The theme id \"{}\" is reserved.", theme.id));
        }
        let Some(index) = self
            .themes
            .iter()
            .position(|existing| existing.id == theme.id)
        else {
            return Err(format!("The theme \"{}\" is not installed.", theme.label));
        };
        canonicalize_theme(&mut theme);
        self.themes[index] = theme.clone();
        let stored = theme.to_stored_value();
        let mut replaced = false;
        let mut next = Vec::with_capacity(self.stored.len());
        for value in self.stored.drain(..) {
            if stored_theme_id(&value).as_deref() == Some(theme.id.as_str()) {
                if !replaced {
                    next.push(stored.clone());
                    replaced = true;
                }
            } else {
                next.push(value);
            }
        }
        self.stored = next;
        Ok(theme)
    }

    /// Replaces `old_id` with `theme`, allowing a rename. Returns an error when the new id is
    /// occupied by another theme.
    pub fn replace(
        &mut self,
        old_id: &str,
        theme: ThemeDefinition,
    ) -> Result<ThemeDefinition, String> {
        if !self.writable {
            return Err(
                "The theme library could not be read. Fix custom-themes.json and try again.".into(),
            );
        }
        if old_id == theme.id {
            return self.update(theme);
        }
        if self.contains(&theme.id) {
            return Err(format!(
                "A theme named \"{}\" is already installed.",
                theme.label
            ));
        }
        self.remove(&[old_id.to_owned()]);
        self.install(theme)
    }

    pub fn remove(&mut self, ids: &[String]) {
        if !self.writable {
            return;
        }
        let removed: BTreeSet<&str> = ids.iter().map(String::as_str).collect();
        if removed.is_empty() {
            return;
        }
        self.themes
            .retain(|theme| !removed.contains(theme.id.as_str()));
        self.stored.retain(|value| {
            stored_theme_id(value).is_some_and(|id| !removed.contains(id.as_str()))
                || stored_theme_id(value).is_none()
        });
    }

    /// Appends ` 2`, ` 3`, ... until both the label and its derived id are free.
    pub fn unique_copy_label(&self, label: &str) -> String {
        let base = format!("{label} copy");
        if !self.contains(&theme_id_from_name(&base)) {
            return base;
        }
        for copy in 2..100 {
            let candidate = format!("{base} {copy}");
            if !self.contains(&theme_id_from_name(&candidate)) {
                return candidate;
            }
        }
        base
    }
}

fn stored_theme_id(value: &Value) -> Option<String> {
    value.as_object()?.get("id")?.as_str().map(str::to_owned)
}

pub fn serialize_theme_file(theme: &ThemeDefinition) -> String {
    let mut map = Map::new();
    map.insert("version".into(), json!(THEME_FILE_VERSION));
    map.insert("id".into(), json!(theme.id));
    map.insert("name".into(), json!(theme.label));
    map.insert("appearance".into(), json!(theme.appearance.wire()));
    map.insert("colors".into(), colors_json(&theme.colors));
    if !theme.variants.is_empty() {
        let mut variants = Map::new();
        for (appearance, colors) in &theme.variants {
            variants.insert(appearance.wire().into(), colors_json(colors));
        }
        map.insert("variants".into(), Value::Object(variants));
    }
    if let Some(collection) = &theme.collection {
        map.insert(
            "collection".into(),
            json!({ "id": collection.id, "label": collection.label }),
        );
    }
    if theme.managed {
        map.insert("managed".into(), json!(true));
    }
    if let Some(css) = &theme.css {
        map.insert("css".into(), json!(css));
    }
    if let Some(syntax) = &theme.syntax {
        map.insert("syntax".into(), syntax.clone());
    }
    format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(map)).unwrap_or_default()
    )
}

pub fn default_colors(appearance: ThemeAppearance) -> BTreeMap<String, String> {
    let source = match appearance {
        ThemeAppearance::Light => LIGHT_PALETTE,
        ThemeAppearance::Dark => DARK_PALETTE,
    };
    source
        .iter()
        .map(|(role, color)| ((*role).to_owned(), (*color).to_owned()))
        .collect()
}

/// `getStandardThemeColors`: the T3 Code palette with the dark canvas the editor uses.
const LIGHT_PALETTE: &[(&str, &str)] = &[
    ("searchMatchBackground", "#ffde8b"),
    ("searchMatchForeground", "#21180a"),
    ("searchMatchActiveBackground", "#eea52b"),
    ("searchMatchActiveForeground", "#21180a"),
    ("canvas", "#fcfcfc"),
    ("chrome", "#fcfcfc"),
    ("toolbar", "#fcfcfc"),
    ("toolbarForeground", "#27272a"),
    ("toolbarBorder", "#e4e4e7"),
    ("toolbarControl", "#ffffff"),
    ("toolbarControlForeground", "#27272a"),
    ("toolbarControlHover", "#f4f4f5"),
    ("surface", "#ffffff"),
    ("surfaceRaised", "#fcfcfc"),
    ("surfaceOverlay", "#ffffff"),
    ("text", "#27272a"),
    ("textMuted", "#71717b"),
    ("border", "#e4e4e7"),
    ("input", "#d4d4d8"),
    ("focus", "#1b4ed8"),
    ("accent", "#1b4ed8"),
    ("accentForeground", "#ffffff"),
    ("secondary", "#fafafa"),
    ("secondaryForeground", "#27272a"),
    ("muted", "#fafafa"),
    ("mutedForeground", "#71717b"),
    ("placeholder", "#71717b"),
    ("secondaryLabel", "#71717b"),
    ("iconMuted", "#71717b"),
    ("error", "#fb2c36"),
    ("errorForeground", "#c10007"),
    ("errorSurface", "#fcebec"),
    ("warning", "#fe9a00"),
    ("warningForeground", "#bb4d00"),
    ("warningSurface", "#fcf4e8"),
    ("update", "#1b4ed8"),
    ("updateForeground", "#1b4ed8"),
    ("updateSurface", "#e0e6f7"),
    ("accentSurface", "#f4f4f5"),
    ("accentSurfaceForeground", "#18181b"),
    ("messageSurface", "#f4f4f5"),
    ("messageForeground", "#27272a"),
    ("messageAction", "#1b4ed8"),
    ("messageActionForeground", "#ffffff"),
    ("messageActionHover", "#3160db"),
    ("codeBackground", "#ffffff"),
    ("codeForeground", "#27272a"),
    ("sidebar", "#fafafa"),
    ("sidebarForeground", "#27272a"),
    ("sidebarMutedForeground", "#71717b"),
    ("sidebarControlSurface", "#f4f4f5"),
    ("sidebarRowHover", "#fcfcfc"),
    ("sidebarRowActive", "#ffffff"),
    ("sidebarRowSelected", "#ffffff"),
    ("sidebarBorder", "#e4e4e7"),
    ("terminalBackground", "#fcfcfc"),
    ("terminalForeground", "#27272a"),
    ("terminalCursor", "#26384e"),
    ("terminalSelection", "#d0d6dd"),
    ("terminalScrollbar", "#d6d6d6"),
    ("terminalScrollbarHover", "#bdbdbd"),
];

const DARK_PALETTE: &[(&str, &str)] = &[
    ("searchMatchBackground", "#8c6c1f"),
    ("searchMatchForeground", "#f5f5f5"),
    ("searchMatchActiveBackground", "#eea52b"),
    ("searchMatchActiveForeground", "#21180a"),
    ("canvas", "#000000"),
    ("chrome", "#0a0a0a"),
    ("toolbar", "#0a0a0a"),
    ("toolbarForeground", "#f5f5f5"),
    ("toolbarBorder", "#191919"),
    ("toolbarControl", "#111111"),
    ("toolbarControlForeground", "#f5f5f5"),
    ("toolbarControlHover", "#141414"),
    ("surface", "#111111"),
    ("surfaceRaised", "#111111"),
    ("surfaceOverlay", "#111111"),
    ("text", "#f5f5f5"),
    ("textMuted", "#818181"),
    ("border", "#191919"),
    ("input", "#1e1e1e"),
    ("focus", "#346bf1"),
    ("accent", "#346bf1"),
    ("accentForeground", "#ffffff"),
    ("secondary", "#111111"),
    ("secondaryForeground", "#f5f5f5"),
    ("muted", "#111111"),
    ("mutedForeground", "#818181"),
    ("placeholder", "#818181"),
    ("secondaryLabel", "#818181"),
    ("iconMuted", "#818181"),
    ("error", "#fb414a"),
    ("errorForeground", "#ff6467"),
    ("errorSurface", "#301214"),
    ("warning", "#fe9a00"),
    ("warningForeground", "#ffb900"),
    ("warningSurface", "#312108"),
    ("update", "#346bf1"),
    ("updateForeground", "#51a2ff"),
    ("updateSurface", "#121b34"),
    ("accentSurface", "#141414"),
    ("accentSurfaceForeground", "#f5f5f5"),
    ("messageSurface", "#141414"),
    ("messageForeground", "#f5f5f5"),
    ("messageAction", "#346bf1"),
    ("messageActionForeground", "#ffffff"),
    ("messageActionHover", "#3061d9"),
    ("codeBackground", "#111111"),
    ("codeForeground", "#f5f5f5"),
    ("sidebar", "#000000"),
    ("sidebarForeground", "#f1f3f7"),
    ("sidebarMutedForeground", "#a3a3a3"),
    ("sidebarControlSurface", "#0a0a0a"),
    ("sidebarRowHover", "#131313"),
    ("sidebarRowActive", "#1a1b1b"),
    ("sidebarRowSelected", "#111111"),
    ("sidebarBorder", "#141414"),
    ("terminalBackground", "#0a0a0a"),
    ("terminalForeground", "#f5f5f5"),
    ("terminalCursor", "#b4cbff"),
    ("terminalSelection", "#343a47"),
    ("terminalScrollbar", "#222222"),
    ("terminalScrollbarHover", "#363636"),
];

/// A CSS color accepted in theme files, converted to gamma-encoded sRGB for previews.
pub fn parse_css_color(value: &str) -> Option<[f32; 3]> {
    parse_css_color_alpha(value).map(|(rgb, _)| rgb)
}

fn parse_css_color_alpha(value: &str) -> Option<([f32; 3], f32)> {
    let input = value.trim();
    if input.is_empty() {
        return None;
    }
    if let Some(parsed) = parse_hex_rgba(input) {
        return Some(parsed);
    }
    let lower = input.to_ascii_lowercase();
    if lower == "transparent" {
        return Some(([0., 0., 0.], 0.));
    }
    for (name, parser) in [
        ("oklch", parse_oklch as fn(&str) -> Option<([f32; 3], f32)>),
        ("oklab", parse_oklab),
        ("rgba", parse_rgb_function),
        ("rgb", parse_rgb_function),
        ("hsla", parse_hsl_function),
        ("hsl", parse_hsl_function),
    ] {
        if let Some(body) = function_body(&lower, name)
            && let Some(parsed) = parser(body)
        {
            return Some(parsed);
        }
    }
    named_color(&lower).map(|rgb| (rgb, 1.))
}

/// `toCanonicalThemeColor`: every stored color is normalized to `oklch(...)`, like the web.
pub fn canonical_theme_color(value: &str) -> Option<String> {
    let input = value.trim();
    let lower = input.to_ascii_lowercase();
    if let Some(body) = function_body(&lower, "oklch") {
        let (parts, alpha) = split_function_args(body);
        if parts.len() != 3 {
            return None;
        }
        let lightness = parse_lightness(&parts[0])?.clamp(0., 1.);
        let chroma = parse_number(&parts[1])?.max(0.);
        let hue = parse_number(parts[2].trim_end_matches("deg"))?;
        let alpha = match alpha.as_deref() {
            Some(value) => parse_alpha(value)?,
            None => 1.,
        };
        return Some(format_oklch(lightness, chroma, hue, alpha));
    }
    if let Some(body) = function_body(&lower, "oklab") {
        let (parts, alpha) = split_function_args(body);
        if parts.len() != 3 {
            return None;
        }
        let lightness = parse_lightness(&parts[0])?;
        let a = parse_number(&parts[1])?;
        let b = parse_number(&parts[2])?;
        let alpha = match alpha.as_deref() {
            Some(value) => parse_alpha(value)?,
            None => 1.,
        };
        return Some(format_oklch(
            lightness,
            a.hypot(b),
            b.atan2(a).to_degrees(),
            alpha,
        ));
    }
    let (rgb, alpha) = parse_css_color_alpha(input)?;
    Some(rgb_to_theme_color(rgb, alpha))
}

fn rgb_to_theme_color(rgb: [f32; 3], alpha: f32) -> String {
    let [lightness, a, b] = srgb_to_oklab(rgb);
    format_oklch(lightness, a.hypot(b), b.atan2(a).to_degrees(), alpha)
}

fn format_oklch(lightness: f32, chroma: f32, hue: f32, alpha: f32) -> String {
    let hue = if chroma < 0.0000005 {
        0.
    } else {
        hue.rem_euclid(360.)
    };
    let body = format!(
        "{} {} {}",
        format_theme_number(lightness, 6),
        format_theme_number(chroma, 6),
        format_theme_number(hue, 3)
    );
    if alpha < 1. {
        format!("oklch({body} / {})", format_theme_number(alpha, 4))
    } else {
        format!("oklch({body})")
    }
}

fn format_theme_number(value: f32, precision: usize) -> String {
    let scale = 10f32.powi(precision as i32);
    let value = if value.abs() < 0.5 / scale { 0. } else { value };
    let mut out = format!("{value:.precision$}");
    if out.contains('.') {
        while out.ends_with('0') {
            out.pop();
        }
        if out.ends_with('.') {
            out.pop();
        }
    }
    if out == "-0" { "0".into() } else { out }
}

fn function_body<'a>(input: &'a str, name: &str) -> Option<&'a str> {
    let rest = input.strip_prefix(name)?;
    let rest = rest.strip_prefix('(')?;
    rest.strip_suffix(')')
}

fn split_function_args(body: &str) -> (Vec<String>, Option<String>) {
    let (components, alpha) = match body.split_once('/') {
        Some((components, alpha)) => (components, Some(alpha.trim().to_owned())),
        None => (body, None),
    };
    let normalized = components.replace(',', " ");
    (
        normalized.split_whitespace().map(str::to_owned).collect(),
        alpha,
    )
}

fn parse_number(value: &str) -> Option<f32> {
    let number = value.parse::<f32>().ok()?;
    number.is_finite().then_some(number)
}

fn parse_rgb_component(value: &str) -> Option<f32> {
    if let Some(percent) = value.strip_suffix('%') {
        return Some((parse_number(percent)? / 100.).clamp(0., 1.));
    }
    Some((parse_number(value)? / 255.).clamp(0., 1.))
}

fn parse_alpha(value: &str) -> Option<f32> {
    if let Some(percent) = value.strip_suffix('%') {
        return Some((parse_number(percent)? / 100.).clamp(0., 1.));
    }
    Some(parse_number(value)?.clamp(0., 1.))
}

fn parse_rgb_function(body: &str) -> Option<([f32; 3], f32)> {
    let (parts, alpha) = split_function_args(body);
    if parts.len() < 3 || parts.len() > 4 {
        return None;
    }
    let alpha = match alpha.as_deref().or(parts.get(3).map(String::as_str)) {
        Some(value) => parse_alpha(value)?,
        None => 1.,
    };
    Some((
        [
            parse_rgb_component(&parts[0])?,
            parse_rgb_component(&parts[1])?,
            parse_rgb_component(&parts[2])?,
        ],
        alpha,
    ))
}

fn parse_hsl_function(body: &str) -> Option<([f32; 3], f32)> {
    let (parts, alpha) = split_function_args(body);
    if parts.len() < 3 || parts.len() > 4 {
        return None;
    }
    let alpha = match alpha.as_deref().or(parts.get(3).map(String::as_str)) {
        Some(value) => parse_alpha(value)?,
        None => 1.,
    };
    let hue = parse_number(parts[0].trim_end_matches("deg"))?;
    let saturation = parse_percent(&parts[1])?;
    let lightness = parse_percent(&parts[2])?;
    let chroma = (1. - (2. * lightness - 1.).abs()) * saturation;
    let hue = hue.rem_euclid(360.) / 60.;
    let x = chroma * (1. - (hue.rem_euclid(2.) - 1.).abs());
    let (r, g, b) = match hue as u32 {
        0 => (chroma, x, 0.),
        1 => (x, chroma, 0.),
        2 => (0., chroma, x),
        3 => (0., x, chroma),
        4 => (x, 0., chroma),
        _ => (chroma, 0., x),
    };
    let m = lightness - chroma / 2.;
    Some(([r + m, g + m, b + m], alpha))
}

fn parse_percent(value: &str) -> Option<f32> {
    let percent = value.strip_suffix('%')?;
    Some((parse_number(percent)? / 100.).clamp(0., 1.))
}

fn parse_oklch(body: &str) -> Option<([f32; 3], f32)> {
    let (parts, alpha) = split_function_args(body);
    if parts.len() != 3 {
        return None;
    }
    let alpha = match alpha.as_deref() {
        Some(value) => parse_alpha(value)?,
        None => 1.,
    };
    let lightness = parse_lightness(&parts[0])?;
    let chroma = parse_number(&parts[1])?.max(0.);
    let hue = parse_number(parts[2].trim_end_matches("deg"))?;
    Some((oklch_to_srgb(lightness.clamp(0., 1.), chroma, hue), alpha))
}

fn parse_oklab(body: &str) -> Option<([f32; 3], f32)> {
    let (parts, alpha) = split_function_args(body);
    if parts.len() != 3 {
        return None;
    }
    let alpha = match alpha.as_deref() {
        Some(value) => parse_alpha(value)?,
        None => 1.,
    };
    Some((
        oklab_to_srgb([
            parse_lightness(&parts[0])?,
            parse_number(&parts[1])?,
            parse_number(&parts[2])?,
        ]),
        alpha,
    ))
}

fn parse_lightness(value: &str) -> Option<f32> {
    match value.strip_suffix('%') {
        Some(percent) => Some((parse_number(percent)? / 100.).clamp(0., 1.)),
        None => parse_number(value),
    }
}

fn is_hex6_or_8(value: &str) -> bool {
    let Some(hex) = value.trim().strip_prefix('#') else {
        return false;
    };
    matches!(hex.len(), 6 | 8) && hex.bytes().all(|byte| byte.is_ascii_hexdigit())
}

fn parse_hex_rgb(value: &str) -> Option<[f32; 3]> {
    parse_hex_rgba(value).map(|(rgb, _)| rgb)
}

fn parse_hex_rgba(value: &str) -> Option<([f32; 3], f32)> {
    let hex = value.strip_prefix('#')?;
    if !matches!(hex.len(), 3 | 4 | 6 | 8) || !hex.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        return None;
    }
    let expanded = match hex.len() {
        3 | 4 => hex
            .chars()
            .flat_map(|character| [character, character])
            .collect::<String>(),
        _ => hex.to_owned(),
    };
    let channel = |range: std::ops::Range<usize>| {
        u8::from_str_radix(&expanded[range], 16)
            .ok()
            .map(|value| f32::from(value) / 255.)
    };
    let alpha = if expanded.len() == 8 {
        channel(6..8)?
    } else {
        1.
    };
    Some(([channel(0..2)?, channel(2..4)?, channel(4..6)?], alpha))
}

fn named_color(value: &str) -> Option<[f32; 3]> {
    let value = value.trim();
    if value.eq_ignore_ascii_case("transparent") {
        return Some([0., 0., 0.]);
    }
    let lower = value.to_ascii_lowercase();
    NAMED_COLORS.lines().find_map(|entry| {
        let (name, hex) = entry.split_once('=')?;
        (name == lower).then(|| parse_hex_rgb(hex)).flatten()
    })
}

fn rgb_hex(rgb: [f32; 3]) -> String {
    let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    format!(
        "#{:02x}{:02x}{:02x}",
        byte(rgb[0]),
        byte(rgb[1]),
        byte(rgb[2])
    )
}

fn paint(value: &str) -> Option<Paint> {
    let [r, g, b] = parse_css_color(value)?;
    let byte = |value: f32| (value.clamp(0., 1.) * 255.).round() as u32;
    Some(Paint::Hex(byte(r) << 16 | byte(g) << 8 | byte(b)))
}

/// The simple editor's two colors expand into a usable palette, like the web's managed themes.
pub fn derive_palette(
    appearance: ThemeAppearance,
    canvas: &str,
    accent: &str,
) -> BTreeMap<String, String> {
    let mut colors = default_colors(appearance);
    let fallback_canvas = match appearance {
        ThemeAppearance::Light => [252. / 255., 252. / 255., 252. / 255.],
        ThemeAppearance::Dark => [0., 0., 0.],
    };
    let canvas = parse_css_color(canvas).unwrap_or(fallback_canvas);
    let accent = parse_css_color(accent).unwrap_or([0.31, 0.36, 0.95]);
    let mixed = |weight: f32| rgb_hex(mix_oklab(accent, canvas, weight));
    let dark = matches!(appearance, ThemeAppearance::Dark);
    colors.insert("canvas".into(), rgb_hex(canvas));
    colors.insert("chrome".into(), rgb_hex(canvas));
    colors.insert("toolbar".into(), rgb_hex(canvas));
    colors.insert("surface".into(), mixed(if dark { 0.05 } else { 0.025 }));
    colors.insert(
        "surfaceRaised".into(),
        mixed(if dark { 0.09 } else { 0.05 }),
    );
    colors.insert(
        "surfaceOverlay".into(),
        mixed(if dark { 0.12 } else { 0.075 }),
    );
    colors.insert("sidebar".into(), mixed(if dark { 0.07 } else { 0.04 }));
    colors.insert(
        "sidebarControlSurface".into(),
        mixed(if dark { 0.12 } else { 0.07 }),
    );
    colors.insert(
        "sidebarRowHover".into(),
        mixed(if dark { 0.11 } else { 0.055 }),
    );
    colors.insert(
        "sidebarRowActive".into(),
        mixed(if dark { 0.16 } else { 0.09 }),
    );
    colors.insert(
        "sidebarRowSelected".into(),
        mixed(if dark { 0.16 } else { 0.09 }),
    );
    colors.insert("border".into(), mixed(if dark { 0.2 } else { 0.14 }));
    colors.insert("input".into(), mixed(if dark { 0.25 } else { 0.18 }));
    colors.insert("secondary".into(), mixed(if dark { 0.14 } else { 0.08 }));
    colors.insert("muted".into(), mixed(if dark { 0.1 } else { 0.06 }));
    colors.insert(
        "accentSurface".into(),
        mixed(if dark { 0.22 } else { 0.13 }),
    );
    colors.insert(
        "messageSurface".into(),
        mixed(if dark { 0.25 } else { 0.16 }),
    );
    colors.insert("accent".into(), rgb_hex(accent));
    colors.insert("focus".into(), rgb_hex(accent));
    colors.insert("update".into(), rgb_hex(accent));
    colors.insert("messageAction".into(), rgb_hex(accent));
    let foreground = if relative_luminance(accent) > 0.45 {
        "#18181b"
    } else {
        "#ffffff"
    };
    colors.insert("accentForeground".into(), foreground.into());
    colors.insert("messageActionForeground".into(), foreground.into());
    canonicalize_colors(&mut colors);
    colors
}

fn relative_luminance(rgb: [f32; 3]) -> f32 {
    let linear = |value: f32| {
        if value <= 0.040_45 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    };
    0.2126 * linear(rgb[0]) + 0.7152 * linear(rgb[1]) + 0.0722 * linear(rgb[2])
}

const NAMED_COLORS: &str = "aliceblue=#f0f8ff

antiquewhite=#faebd7
aqua=#00ffff
aquamarine=#7fffd4
azure=#f0ffff
beige=#f5f5dc
bisque=#ffe4c4
black=#000000
blanchedalmond=#ffebcd
blue=#0000ff
blueviolet=#8a2be2
brown=#a52a2a
burlywood=#deb887
cadetblue=#5f9ea0
chartreuse=#7fff00
chocolate=#d2691e
coral=#ff7f50
cornflowerblue=#6495ed
cornsilk=#fff8dc
crimson=#dc143c
cyan=#00ffff
darkblue=#00008b
darkcyan=#008b8b
darkgoldenrod=#b8860b
darkgray=#a9a9a9
darkgreen=#006400
darkgrey=#a9a9a9
darkkhaki=#bdb76b
darkmagenta=#8b008b
darkolivegreen=#556b2f
darkorange=#ff8c00
darkorchid=#9932cc
darkred=#8b0000
darksalmon=#e9967a
darkseagreen=#8fbc8f
darkslateblue=#483d8b
darkslategray=#2f4f4f
darkslategrey=#2f4f4f
darkturquoise=#00ced1
darkviolet=#9400d3
deeppink=#ff1493
deepskyblue=#00bfff
dimgray=#696969
dimgrey=#696969
dodgerblue=#1e90ff
firebrick=#b22222
floralwhite=#fffaf0
forestgreen=#228b22
fuchsia=#ff00ff
gainsboro=#dcdcdc
ghostwhite=#f8f8ff
gold=#ffd700
goldenrod=#daa520
gray=#808080
green=#008000
greenyellow=#adff2f
grey=#808080
honeydew=#f0fff0
hotpink=#ff69b4
indianred=#cd5c5c
indigo=#4b0082

ivory=#fffff0
khaki=#f0e68c
lavender=#e6e6fa
lavenderblush=#fff0f5
lawngreen=#7cfc00
lemonchiffon=#fffacd
lightblue=#add8e6
lightcoral=#f08080
lightcyan=#e0ffff
lightgoldenrodyellow=#fafad2
lightgray=#d3d3d3
lightgreen=#90ee90
lightgrey=#d3d3d3
lightpink=#ffb6c1
lightsalmon=#ffa07a
lightseagreen=#20b2aa
lightskyblue=#87cefa
lightslategray=#778899
lightslategrey=#778899
lightsteelblue=#b0c4de
lightyellow=#ffffe0
lime=#00ff00
limegreen=#32cd32
linen=#faf0e6
magenta=#ff00ff
maroon=#800000
mediumaquamarine=#66cdaa
mediumblue=#0000cd
mediumorchid=#ba55d3
mediumpurple=#9370db
mediumseagreen=#3cb371
mediumslateblue=#7b68ee
mediumspringgreen=#00fa9a
mediumturquoise=#48d1cc
mediumvioletred=#c71585
midnightblue=#191970
mintcream=#f5fffa
mistyrose=#ffe4e1
moccasin=#ffe4b5
navajowhite=#ffdead
navy=#000080
oldlace=#fdf5e6
olive=#808000
olivedrab=#6b8e23
orange=#ffa500
orangered=#ff4500
orchid=#da70d6
palegoldenrod=#eee8aa
palegreen=#98fb98
paleturquoise=#afeeee
palevioletred=#db7093
papayawhip=#ffefd5
peachpuff=#ffdab9
peru=#cd853f
pink=#ffc0cb
plum=#dda0dd
powderblue=#b0e0e6
purple=#800080
rebeccapurple=#663399
red=#ff0000
rosybrown=#bc8f8f
royalblue=#4169e1
saddlebrown=#8b4513
salmon=#fa8072
sandybrown=#f4a460
seagreen=#2e8b57
seashell=#fff5ee
sienna=#a0522d
silver=#c0c0c0
skyblue=#87ceeb
slateblue=#6a5acd
slategray=#708090
slategrey=#708090
snow=#fffafa
springgreen=#00ff7f
steelblue=#4682b4
tan=#d2b48c
teal=#008080
thistle=#d8bfd8
tomato=#ff6347
turquoise=#40e0d0
violet=#ee82ee
wheat=#f5deb3
white=#ffffff
whitesmoke=#f5f5f5
yellow=#ffff00
yellowgreen=#9acd32";

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn theme(id: &str, label: &str, appearance: ThemeAppearance) -> ThemeDefinition {
        let mut colors = default_colors(appearance);
        colors.insert("canvas".into(), "#112233".into());
        ThemeDefinition {
            id: id.into(),
            label: label.into(),
            appearance,
            colors,
            variants: BTreeMap::new(),
            syntax: None,
            collection: None,
            managed: false,
            css: None,
        }
    }

    #[test]
    fn theme_ids_follow_the_web_slug_and_validation_rules() {
        assert_eq!(theme_id_from_name("  Rosewood  "), "rosewood");
        assert_eq!(theme_id_from_name("Tokyo Night!"), "tokyo-night");
        assert_eq!(theme_id_from_name(""), "custom-theme");
        assert!(theme_id_from_name("夜").starts_with("theme-"));
        assert!(is_valid_theme_id("rosewood-2"));
        assert!(!is_valid_theme_id("Rosewood"));
        assert!(!is_valid_theme_id("-rosewood"));
        assert!(!is_valid_theme_id(&"a".repeat(49)));
        assert!(is_reserved_theme_id("t3-chat"));
        assert!(!is_reserved_theme_id("rosewood"));
    }

    #[test]
    fn theme_file_validation_matches_the_import_contract() {
        let valid = json!({
            "version": 1,
            "name": "Rosewood",
            "appearance": "dark",
            "colors": { "canvas": "#101014", "accent": "oklch(0.62 0.2 280)" },
            "variants": { "light": { "canvas": "#faf7f5" } },
            "collection": { "id": "open-vsx:rosewood", "label": "Rosewood" },
            "css": "[data-workspace-area] { color: red; }"
        });
        let parsed = parse_theme_file(&valid).expect("valid theme file");
        assert_eq!(parsed.id, "rosewood");
        assert_eq!(parsed.label, "Rosewood");
        assert_eq!(parsed.appearance, ThemeAppearance::Dark);
        assert_eq!(
            parsed.colors["canvas"],
            canonical_theme_color("#101014").unwrap()
        );
        assert_eq!(
            parsed.colors["accent"],
            canonical_theme_color("oklch(0.62 0.2 280)").unwrap()
        );
        assert!(parsed.variants.contains_key(&ThemeAppearance::Light));
        assert_eq!(
            parsed
                .collection
                .as_ref()
                .map(|collection| collection.id.as_str()),
            Some("open-vsx:rosewood")
        );
        assert!(serialize_theme_file(&parsed).contains("\"version\": 1"));

        let mut bad_version = valid.clone();
        bad_version["version"] = json!(2);
        assert!(parse_theme_file(&bad_version).is_err());
        let mut bad_role = valid.clone();
        bad_role["colors"]["notARole"] = json!("#fff");
        assert!(parse_theme_file(&bad_role).is_err());
        let mut bad_color = valid.clone();
        bad_color["colors"]["canvas"] = json!("not-a-color");
        assert!(parse_theme_file(&bad_color).is_err());
        let mut repeated = valid.clone();
        repeated["variants"]["dark"] = json!({ "canvas": "#000" });
        assert!(parse_theme_file(&repeated).is_err());
        let mut reserved = valid;
        reserved["id"] = json!("t3-chat");
        assert!(parse_theme_file(&reserved).is_err());
    }

    #[test]
    fn stored_themes_are_lenient_and_round_trip_unknown_entries() {
        let raw = json!([
            { "id": "valid", "label": "Valid", "appearance": "light", "colors": { "canvas": "#fff", "bogus": "#000" } },
            { "id": "t3-chat", "label": "Reserved", "appearance": "light", "colors": {} },
            { "id": "bad", "label": "Bad", "appearance": "light" },
            { "id": "valid", "label": "Duplicate", "appearance": "dark", "colors": {} }
        ]);
        let library = ThemeLibrary::parse(&raw.to_string()).expect("library");
        assert_eq!(library.themes.len(), 1);
        assert_eq!(library.themes[0].id, "valid");
        assert_eq!(
            library.themes[0].colors["canvas"],
            canonical_theme_color("#fff").unwrap()
        );
        assert!(!library.themes[0].colors.contains_key("bogus"));
        let round_trip = ThemeLibrary::parse(&library.to_json()).expect("round trip");
        assert_eq!(round_trip.stored, library.stored);
    }

    #[test]
    fn library_mutations_keep_the_raw_entries_in_sync() {
        let mut library = ThemeLibrary::default();
        let first = library
            .install(theme("rosewood", "Rosewood", ThemeAppearance::Light))
            .unwrap();
        assert!(library.install(first.clone()).is_err());
        let mut renamed = first;
        renamed.id = "rosewood-dark".into();
        renamed.label = "Rosewood Dark".into();
        library.replace("rosewood", renamed).unwrap();
        assert!(!library.contains("rosewood"));
        assert!(library.contains("rosewood-dark"));
        library.remove(&["rosewood-dark".into()]);
        assert!(library.themes.is_empty());
        assert!(library.stored.is_empty());
    }

    #[test]
    fn library_persists_to_a_path() {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let path = std::env::temp_dir().join(format!(
            "t3-gpui-themes-{}-{}.json",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        let mut library = ThemeLibrary::default();
        library
            .install(theme("rosewood", "Rosewood", ThemeAppearance::Light))
            .unwrap();
        std::fs::write(&path, library.to_json()).unwrap();
        let loaded = ThemeLibrary::parse(&std::fs::read_to_string(&path).unwrap()).unwrap();
        assert_eq!(loaded.themes, library.themes);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn an_unreadable_library_refuses_writes() {
        let mut library = ThemeLibrary {
            writable: false,
            ..ThemeLibrary::default()
        };
        assert!(
            library
                .install(theme("rosewood", "Rosewood", ThemeAppearance::Light))
                .is_err()
        );
        assert!(library.themes.is_empty());
    }

    #[test]
    fn css_colors_cover_the_formats_theme_files_use() {
        assert_eq!(parse_css_color("#fff"), Some([1., 1., 1.]));
        assert_eq!(parse_css_color("#00000080"), Some([0., 0., 0.]));
        assert_eq!(parse_css_color("rgb(255, 0, 0)"), Some([1., 0., 0.]));
        assert_eq!(parse_css_color("rgb(100% 0% 0% / 50%)"), Some([1., 0., 0.]));
        assert!(parse_css_color("hsl(120, 100%, 25%)").is_some());
        assert!(parse_css_color("oklch(0.62 0.2 280)").is_some());
        assert!(parse_css_color("oklab(0.6 -0.1 0.1)").is_some());
        assert!(parse_css_color("rebeccapurple").is_some());
        assert!(parse_css_color("var(--accent)").is_none());
        assert!(parse_css_color("not-a-color").is_none());
        assert!(parse_css_color("").is_none());
        assert_eq!(
            canonical_theme_color("#00000080").unwrap(),
            "oklch(0 0 0 / 0.502)"
        );
        assert_eq!(
            canonical_theme_color("transparent").unwrap(),
            "oklch(0 0 0 / 0)"
        );
        assert!(canonical_theme_color("RGB(255, 0, 0)").is_some());
    }

    #[test]
    fn derived_palettes_keep_the_seed_colors_and_readable_action_foreground() {
        let light = derive_palette(ThemeAppearance::Light, "#faf7f5", "#8b2c5a");
        assert_eq!(light["canvas"], canonical_theme_color("#faf7f5").unwrap());
        assert_eq!(light["accent"], canonical_theme_color("#8b2c5a").unwrap());
        assert_eq!(light["messageAction"], light["accent"]);
        assert_eq!(
            light["messageActionForeground"],
            canonical_theme_color("#ffffff").unwrap()
        );
        let dark = derive_palette(ThemeAppearance::Dark, "#101014", "#f5d76e");
        assert_eq!(
            dark["messageActionForeground"],
            canonical_theme_color("#18181b").unwrap()
        );
    }

    #[test]
    fn builtin_cards_carry_the_preview_roles_of_both_halves() {
        for id in ThemeId::ALL {
            let card = ThemeDefinition::builtin(id);
            assert_eq!(
                card.modes(),
                vec![ThemeAppearance::Light, ThemeAppearance::Dark]
            );
            assert!(card.colors.contains_key("canvas"));
            assert!(card.variants[&ThemeAppearance::Dark].contains_key("accent"));
        }
    }

    #[test]
    fn environment_theme_contract_accepts_the_server_file_shape() {
        let file = json!({
            "version": 1,
            "name": "Night Shift",
            "appearance": "dark",
            "canvas": "#101014",
            "accent": "#8b2c5a",
            "colors": { "sidebar": "#15101c", "customRole": "not a css color" },
            "variants": { "light": { "canvas": "#faf7f5" } },
            "css": "[data-workspace-area] { color: red; }"
        });
        let theme = parse_environment_theme_file(&file).expect("environment theme file");
        assert_eq!(theme.id, "night-shift");
        assert_eq!(theme.label, "Night Shift");
        assert_eq!(theme.appearance, ThemeAppearance::Dark);
        assert!(theme.variants.contains_key(&ThemeAppearance::Light));
        assert_eq!(theme.colors["customRole"], "not a css color".to_owned());

        let mut streamed = file.clone();
        streamed["id"] = json!("night-shift");
        assert_eq!(
            parse_environment_theme(&streamed).unwrap().id,
            "night-shift"
        );
        let mut invalid_id = streamed;
        invalid_id["id"] = json!("system");
        assert!(parse_environment_theme(&invalid_id).is_err());
        let mut invalid_seed = file;
        invalid_seed["canvas"] = json!("red");
        assert!(parse_environment_theme_file(&invalid_seed).is_err());
    }
}
