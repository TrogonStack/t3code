//! The Appearance tab's Color scheme, Themes and Interface sections. The Interface keys are client
//! settings (`ClientSettingsSchema`, contracts/src/settings.ts:389-583) kept in
//! `client-settings.json` beside the other tabs' keys. The web keeps the color mode and the theme
//! halves in `localStorage` (`useTheme.ts`), so the desktop keeps them in `appearance-theme.json`
//! next to that file.

use crate::settings::{SearchItem, Section};
use crate::sidebar_row_layout::{self, Layout as SidebarRowLayout};
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, OnceLock, RwLock};

/// `chatWidth` (settings.ts:393), labels from `CHAT_WIDTH_LABELS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChatWidth {
    Comfortable,
    Wide,
    Full,
}

impl ChatWidth {
    pub const ALL: &'static [Self] = &[Self::Comfortable, Self::Wide, Self::Full];
    /// The web's `--chat-content-max-width` for `comfortable` (`46rem`).
    pub const COMFORTABLE_MAX: f32 = 736.;
    /// The web's `--chat-content-max-width` for `wide` (`72rem`).
    pub const WIDE_MAX: f32 = 1152.;

    pub fn wire(self) -> &'static str {
        match self {
            Self::Comfortable => "comfortable",
            Self::Wide => "wide",
            Self::Full => "full",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Comfortable => "Comfortable",
            Self::Wide => "Wide",
            Self::Full => "Full",
        }
    }

    pub fn menu_label(self) -> &'static str {
        match self {
            Self::Comfortable => "Comfortable (default)",
            other => other.label(),
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.wire() == value)
    }

    /// The normal message/composer lane's max width. `None` is Full, which fills the lane.
    pub fn lane_max(self) -> Option<f32> {
        match self {
            Self::Comfortable => Some(Self::COMFORTABLE_MAX),
            Self::Wide => Some(Self::WIDE_MAX),
            Self::Full => None,
        }
    }

    /// `lane_max` clamped to the room available, as the web's flex column does.
    pub fn resolve(self, lane: f32) -> f32 {
        let lane = lane.max(0.);
        self.lane_max().map_or(lane, |max| max.min(lane))
    }
}

/// `htmlPreviewWidth` (settings.ts:373), labels from `HTML_PREVIEW_WIDTH_LABELS`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HtmlPreviewWidth {
    Chat,
    Wide,
    Full,
}

impl HtmlPreviewWidth {
    pub const ALL: &'static [Self] = &[Self::Chat, Self::Wide, Self::Full];
    /// The web's `--html-preview-max-width` for `wide` (`72rem`). Chat and Full follow the
    /// chat column and available lane respectively.
    pub const WIDE_MAX: f32 = ChatWidth::WIDE_MAX;

    pub fn wire(self) -> &'static str {
        match self {
            Self::Chat => "chat",
            Self::Wide => "wide",
            Self::Full => "full",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Chat => "Match chat",
            Self::Wide => "Wide",
            Self::Full => "Full",
        }
    }

    pub fn menu_label(self) -> &'static str {
        match self {
            Self::Chat => "Match chat (default)",
            other => other.label(),
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.wire() == value)
    }

    /// The preview lane's max width for the active Chat width. `None` is Full, which fills the
    /// available lane. Wide never narrows below the chat column, as `chatCanvasLayout` does.
    pub fn lane_max(self, chat: ChatWidth) -> Option<f32> {
        match self {
            Self::Chat => chat.lane_max(),
            Self::Wide => chat.lane_max().map(|max| max.max(Self::WIDE_MAX)),
            Self::Full => None,
        }
    }

    /// The web's `chatCanvasLayout`: Wide and Full never make the preview narrower than the
    /// chat column, and the lane clips the maximum.
    pub fn resolve(self, chat_column: f32, lane: f32) -> f32 {
        let lane = lane.max(0.);
        let chat = chat_column.clamp(0., lane);
        let desired = match self {
            Self::Chat => chat,
            Self::Wide => Self::WIDE_MAX.max(chat),
            Self::Full => lane,
        };
        desired.min(lane)
    }
}

/// `effortDisplay` (settings.ts:402).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EffortDisplay {
    Label,
    Bars,
}

impl EffortDisplay {
    pub const ALL: &'static [Self] = &[Self::Label, Self::Bars];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Label => "label",
            Self::Bars => "bars",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Label => "Word",
            Self::Bars => "Bars",
        }
    }

    pub fn menu_label(self) -> &'static str {
        match self {
            Self::Label => "Word (default)",
            Self::Bars => "Bars",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.wire() == value)
    }
}

/// The release channel the desktop shell presents (`APP_STAGE_LABEL` on the web).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Stage {
    Dev,
    Nightly,
    Latest,
}

impl Stage {
    pub fn current() -> Self {
        match option_env!("T3CODE_GPUI_STAGE") {
            Some("nightly") => Self::Nightly,
            Some("latest") => Self::Latest,
            Some("dev") => Self::Dev,
            _ if cfg!(debug_assertions) => Self::Dev,
            _ => Self::Latest,
        }
    }

    fn artwork(self) -> Option<StageArtwork> {
        match self {
            Self::Dev => Some(StageArtwork::Dev),
            Self::Nightly => Some(StageArtwork::Nightly),
            Self::Latest => None,
        }
    }

    pub fn pill_label(self) -> Option<&'static str> {
        match self {
            Self::Dev => Some("Dev"),
            Self::Nightly => Some("Nightly"),
            Self::Latest => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StageArtwork {
    Dev,
    Nightly,
}

/// `environmentIdentificationMode` (settings.ts:446).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EnvironmentIdentification {
    Artwork,
    NightlyArtwork,
    DevArtwork,
    Pill,
    None,
}

impl EnvironmentIdentification {
    /// The web's channel-aware menu: `artwork` follows the running channel.
    pub fn options(stage: Stage) -> &'static [(Self, &'static str)] {
        match stage {
            Stage::Dev => &[
                (Self::Artwork, "Dev artwork"),
                (Self::NightlyArtwork, "Nightly artwork"),
                (Self::Pill, "Version pill"),
                (Self::None, "None"),
            ],
            Stage::Nightly => &[
                (Self::Artwork, "Nightly artwork"),
                (Self::DevArtwork, "Dev artwork"),
                (Self::Pill, "Version pill"),
                (Self::None, "None"),
            ],
            Stage::Latest => &[
                (Self::Artwork, "None"),
                (Self::NightlyArtwork, "Nightly artwork"),
                (Self::DevArtwork, "Dev artwork"),
            ],
        }
    }

    pub fn wire(self) -> &'static str {
        match self {
            Self::Artwork => "artwork",
            Self::NightlyArtwork => "nightly-artwork",
            Self::DevArtwork => "dev-artwork",
            Self::Pill => "pill",
            Self::None => "none",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Artwork => "Artwork",
            Self::NightlyArtwork => "Nightly artwork",
            Self::DevArtwork => "Dev artwork",
            Self::Pill => "Version pill",
            Self::None => "None",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        [
            Self::Artwork,
            Self::NightlyArtwork,
            Self::DevArtwork,
            Self::Pill,
            Self::None,
        ]
        .into_iter()
        .find(|v| v.wire() == value)
    }

    /// The label for the running channel, including values another channel wrote.
    pub fn label_for(self, stage: Stage) -> &'static str {
        Self::options(stage)
            .iter()
            .find(|(value, _)| *value == self)
            .map_or_else(|| self.label(), |(_, label)| *label)
    }

    pub fn index(self, stage: Stage) -> usize {
        Self::options(stage)
            .iter()
            .position(|(value, _)| *value == self)
            .unwrap_or(0)
    }

    pub fn artwork(self, stage: Stage) -> Option<StageArtwork> {
        match self {
            Self::Artwork => stage.artwork(),
            Self::NightlyArtwork => Some(StageArtwork::Nightly),
            Self::DevArtwork => Some(StageArtwork::Dev),
            Self::Pill | Self::None => None,
        }
    }

    pub fn description(stage: Stage) -> &'static str {
        match stage.artwork() {
            Some(_) => "Choose how Dev and Nightly environments are identified.",
            None => "Show Dev or Nightly artwork in the sidebar header.",
        }
    }
}

/// One entry of the "Thread details" menu: its sparse-map key, label, and default.
#[derive(Clone, Copy, Debug)]
pub struct ThreadItem {
    pub key: &'static str,
    pub label: &'static str,
    pub default_visible: bool,
    /// `usage` and `context` follow the retired `threadDetailsUsageEnabled` flag.
    pub follows_usage_flag: bool,
}

/// `THREAD_DETAILS_ITEMS`, in menu order.
pub const THREAD_ITEMS: [ThreadItem; 15] = [
    ThreadItem::on("environment", "Environment and worktree"),
    ThreadItem::on("openIn", "Open in editor"),
    ThreadItem::on("scripts", "Project scripts"),
    ThreadItem::on("branch", "Branch and pull request"),
    ThreadItem::on("gitActions", "Git actions"),
    ThreadItem::on("repositories", "Repositories"),
    ThreadItem::on("changes", "Changes"),
    ThreadItem::on("servers", "Servers"),
    ThreadItem::on("automations", "Automations"),
    ThreadItem::on("lineage", "Lineage"),
    ThreadItem::on("sideChats", "Side chats"),
    ThreadItem::off("tasks", "Agent tasks"),
    ThreadItem::usage("usage", "Usage limits"),
    ThreadItem::usage("context", "Context window"),
    ThreadItem::off("machineLoad", "Machine load"),
];

impl ThreadItem {
    const fn on(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            default_visible: true,
            follows_usage_flag: false,
        }
    }

    const fn off(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            default_visible: false,
            follows_usage_flag: false,
        }
    }

    const fn usage(key: &'static str, label: &'static str) -> Self {
        Self {
            key,
            label,
            default_visible: false,
            follows_usage_flag: true,
        }
    }
}

/// A movable section of the details card. A block can hold more than one toggle.
#[derive(Clone, Copy, Debug)]
pub struct ThreadBlock {
    pub id: &'static str,
    pub group: &'static str,
    pub items: &'static [&'static str],
}

/// `THREAD_DETAILS_BLOCKS`, in default order.
pub const THREAD_BLOCKS: [ThreadBlock; 13] = [
    ThreadBlock {
        id: "environment",
        group: "workspace",
        items: &["environment"],
    },
    ThreadBlock {
        id: "openIn",
        group: "workspace",
        items: &["openIn"],
    },
    ThreadBlock {
        id: "scripts",
        group: "workspace",
        items: &["scripts"],
    },
    ThreadBlock {
        id: "branch",
        group: "versionControl",
        items: &["branch"],
    },
    ThreadBlock {
        id: "git",
        group: "versionControl",
        items: &["gitActions", "changes"],
    },
    ThreadBlock {
        id: "repositories",
        group: "versionControl",
        items: &["repositories"],
    },
    ThreadBlock {
        id: "servers",
        group: "",
        items: &["servers"],
    },
    ThreadBlock {
        id: "automations",
        group: "",
        items: &["automations"],
    },
    ThreadBlock {
        id: "relationships",
        group: "",
        items: &["lineage", "sideChats"],
    },
    ThreadBlock {
        id: "tasks",
        group: "",
        items: &["tasks"],
    },
    ThreadBlock {
        id: "usage",
        group: "",
        items: &["usage"],
    },
    ThreadBlock {
        id: "context",
        group: "",
        items: &["context"],
    },
    ThreadBlock {
        id: "machineLoad",
        group: "",
        items: &["machineLoad"],
    },
];

pub fn default_thread_order() -> Vec<String> {
    THREAD_BLOCKS
        .iter()
        .map(|block| block.id.to_owned())
        .collect()
}

pub fn block_for_item(key: &str) -> &'static str {
    THREAD_BLOCKS
        .iter()
        .find(|block| block.items.contains(&key))
        .map_or("", |block| block.id)
}

/// The Interface section's settings, with `DEFAULT_CLIENT_SETTINGS` defaults.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppearanceSettings {
    /// `appearanceContrast`, 50..=200 step 5, default 100.
    pub contrast: u32,
    /// `glassOpacity`, 40..=100 step 5, default 80.
    pub glass_opacity: u32,
    /// `panelAnimationDurationMs`, 0..=400 step 25, default 0.
    pub panel_animation_ms: u32,
    pub chat_width: ChatWidth,
    pub html_preview_width: HtmlPreviewWidth,
    pub effort_display: EffortDisplay,
    pub environment_identification: EnvironmentIdentification,
    /// `mathRenderingEnabled`, default off.
    pub math_rendering: bool,
    /// `persistComposerContextStrip`, default off.
    pub composer_context: bool,
    /// `threadDetailsItems`: only the choices that differ from their default.
    pub thread_items: BTreeMap<String, bool>,
    /// `threadDetailsUsageEnabled`, default off.
    pub thread_usage_flag: bool,
    /// `threadDetailsOrder`, resolved so newly added blocks take their default place.
    pub thread_order: Vec<String>,
    /// `sidebarRowLayout`.
    pub sidebar_row_layout: SidebarRowLayout,
}

pub const CONTRAST: Slide = Slide::new(50, 200, 5, 100);
pub const GLASS: Slide = Slide::new(40, 100, 5, 80);
pub const PANEL_MS: Slide = Slide::new(0, 400, 25, 0);

/// Bounds of a stepped integer slider.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Slide {
    pub min: u32,
    pub max: u32,
    pub step: u32,
    pub default: u32,
}

impl Slide {
    const fn new(min: u32, max: u32, step: u32, default: u32) -> Self {
        Self {
            min,
            max,
            step,
            default,
        }
    }

    /// Accepts only a value the schema accepts: in range and on a step.
    pub fn valid(self, value: u32) -> bool {
        (self.min..=self.max).contains(&value) && (value - self.min).is_multiple_of(self.step)
    }
}

impl Default for AppearanceSettings {
    fn default() -> Self {
        Self {
            contrast: CONTRAST.default,
            glass_opacity: GLASS.default,
            panel_animation_ms: PANEL_MS.default,
            chat_width: ChatWidth::Comfortable,
            html_preview_width: HtmlPreviewWidth::Chat,
            effort_display: EffortDisplay::Label,
            environment_identification: EnvironmentIdentification::Artwork,
            math_rendering: false,
            composer_context: false,
            thread_items: BTreeMap::new(),
            thread_usage_flag: false,
            thread_order: default_thread_order(),
            sidebar_row_layout: SidebarRowLayout::default(),
        }
    }
}

fn resolve_thread_order(value: Option<&Value>) -> Vec<String> {
    let mut order: Vec<String> = value
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|id| THREAD_BLOCKS.iter().any(|block| block.id == *id))
        .fold(Vec::new(), |mut order, id| {
            if !order.iter().any(|known| known == id) {
                order.push(id.to_owned());
            }
            order
        });
    let defaults = default_thread_order();
    for (index, id) in defaults.iter().enumerate() {
        if order.iter().any(|known| known == id) {
            continue;
        }
        let at = index
            .checked_sub(1)
            .and_then(|previous| defaults.get(previous))
            .and_then(|previous| order.iter().position(|known| known == previous))
            .map_or(0, |previous| previous + 1);
        order.insert(at, id.clone());
    }
    order
}

/// The document is bare or wrapped as `{"settings": {...}}` (`decodeClientSettingsJson`).
fn fields(value: &Value) -> Option<&Map<String, Value>> {
    let object = value.as_object()?;
    match object.get("settings") {
        Some(Value::Object(inner)) => Some(inner),
        _ => Some(object),
    }
}

impl AppearanceSettings {
    pub fn parse(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let map = fields(&value)?;
        let d = Self::default();
        let flag =
            |key: &str, fallback: bool| map.get(key).and_then(Value::as_bool).unwrap_or(fallback);
        let choice = |key: &str| map.get(key).and_then(Value::as_str);
        let slide = |key: &str, range: Slide| {
            map.get(key)
                .and_then(Value::as_u64)
                .and_then(|v| u32::try_from(v).ok())
                .filter(|v| range.valid(*v))
                .unwrap_or(range.default)
        };
        let thread_items = map
            .get("threadDetailsItems")
            .and_then(Value::as_object)
            .map(|items| {
                THREAD_ITEMS
                    .iter()
                    .filter_map(|item| {
                        let on = items.get(item.key)?.as_bool()?;
                        Some((item.key.to_owned(), on))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let thread_order = resolve_thread_order(map.get("threadDetailsOrder"));
        let sidebar_row_layout = sidebar_row_layout::parse(map.get("sidebarRowLayout"));
        Some(Self {
            contrast: slide("appearanceContrast", CONTRAST),
            glass_opacity: slide("glassOpacity", GLASS),
            panel_animation_ms: slide("panelAnimationDurationMs", PANEL_MS),
            chat_width: choice("chatWidth")
                .and_then(ChatWidth::from_wire)
                .unwrap_or(d.chat_width),
            html_preview_width: choice("htmlPreviewWidth")
                .and_then(HtmlPreviewWidth::from_wire)
                .unwrap_or(d.html_preview_width),
            effort_display: choice("effortDisplay")
                .and_then(EffortDisplay::from_wire)
                .unwrap_or(d.effort_display),
            environment_identification: choice("environmentIdentificationMode")
                .and_then(EnvironmentIdentification::from_wire)
                .unwrap_or(d.environment_identification),
            math_rendering: flag("mathRenderingEnabled", d.math_rendering),
            composer_context: flag("persistComposerContextStrip", d.composer_context),
            thread_items,
            thread_usage_flag: flag("threadDetailsUsageEnabled", d.thread_usage_flag),
            thread_order,
            sidebar_row_layout,
        })
    }

    pub fn entries(&self) -> [(&'static str, Value); 13] {
        let items: Map<String, Value> = self
            .thread_items
            .iter()
            .map(|(key, on)| (key.clone(), json!(on)))
            .collect();
        let order = if self.order_is_default() {
            Vec::new()
        } else {
            self.thread_order.clone()
        };
        [
            ("appearanceContrast", json!(self.contrast)),
            ("glassOpacity", json!(self.glass_opacity)),
            ("panelAnimationDurationMs", json!(self.panel_animation_ms)),
            ("chatWidth", json!(self.chat_width.wire())),
            ("htmlPreviewWidth", json!(self.html_preview_width.wire())),
            ("effortDisplay", json!(self.effort_display.wire())),
            (
                "environmentIdentificationMode",
                json!(self.environment_identification.wire()),
            ),
            ("mathRenderingEnabled", json!(self.math_rendering)),
            ("persistComposerContextStrip", json!(self.composer_context)),
            ("threadDetailsItems", Value::Object(items)),
            ("threadDetailsUsageEnabled", json!(self.thread_usage_flag)),
            ("threadDetailsOrder", json!(order)),
            ("sidebarRowLayout", self.sidebar_row_layout.to_json()),
        ]
    }

    /// Writes these keys into `existing`, keeping every key this tab does not own.
    pub fn to_json(&self, existing: Option<&str>) -> String {
        let mut document = existing
            .and_then(|text| serde_json::from_str::<Value>(text).ok())
            .filter(Value::is_object)
            .unwrap_or_else(|| json!({}));
        let target = match document.get_mut("settings") {
            Some(inner) if inner.is_object() => inner,
            _ => &mut document,
        };
        if let Some(map) = target.as_object_mut() {
            for (key, value) in self.entries() {
                map.insert(key.to_owned(), value);
            }
        }
        document.to_string()
    }

    pub fn load() -> Self {
        crate::settings::DeviceSettings::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    /// Re-reads the file first, so keys the other tabs saved in the meantime survive.
    pub fn save(&self) {
        publish_runtime(self);
        if let Some(path) = crate::settings::DeviceSettings::path() {
            let existing = std::fs::read_to_string(&path).ok();
            let _ = std::fs::write(path, self.to_json(existing.as_deref()));
        }
    }

    fn default_item_on(&self, item: &ThreadItem) -> bool {
        if item.follows_usage_flag {
            return self.thread_usage_flag;
        }
        if item.key == "repositories" {
            return self.thread_items.get("gitActions").copied().unwrap_or(true);
        }
        item.default_visible
    }

    /// Whether a thread-details item is shown (`resolveThreadDetailsItems`).
    pub fn item_on(&self, item: &ThreadItem) -> bool {
        self.thread_items
            .get(item.key)
            .copied()
            .unwrap_or_else(|| self.default_item_on(item))
    }

    /// `{enabled} of 12 on`.
    pub fn items_on(&self) -> usize {
        THREAD_ITEMS
            .iter()
            .filter(|item| self.item_on(item))
            .count()
    }

    /// Stores only a choice that differs from the default, as the web does.
    pub fn set_item(&mut self, item: &ThreadItem, on: bool) {
        let was_on = self.item_on(item);
        let default = self.default_item_on(item);
        if on == default {
            self.thread_items.remove(item.key);
        } else {
            self.thread_items.insert(item.key.to_owned(), on);
        }
        if item.key == "gitActions" && !self.thread_items.contains_key("repositories") {
            self.thread_items.insert("repositories".to_owned(), was_on);
        }
    }

    pub fn order_is_default(&self) -> bool {
        self.thread_order == default_thread_order()
    }

    /// The menu order, matching the web's toggle list. Card section order is separate.
    pub fn ordered_items(&self) -> Vec<&'static ThreadItem> {
        THREAD_ITEMS.iter().collect()
    }

    pub fn move_item(&mut self, item: &ThreadItem, delta: isize) {
        let id = block_for_item(item.key);
        let Some(from) = self.thread_order.iter().position(|block| block == id) else {
            return;
        };
        let to = from
            .saturating_add_signed(delta)
            .min(self.thread_order.len().saturating_sub(1));
        if from == to {
            return;
        }
        let block = self.thread_order.remove(from);
        self.thread_order.insert(to, block);
    }

    /// Whether the Thread details row differs from its default.
    pub fn items_changed(&self) -> bool {
        !self.thread_items.is_empty() || self.thread_usage_flag || !self.order_is_default()
    }

    pub fn reset_items(&mut self) {
        self.thread_items.clear();
        self.thread_usage_flag = false;
        self.thread_order = default_thread_order();
    }
}

/// The subset of Appearance the app shell reads while rendering. The settings panel publishes
/// this when it saves, so a change applies without rereading the settings file per frame.
#[derive(Clone, Debug)]
pub struct RuntimeAppearance {
    pub chat_width: ChatWidth,
    pub html_preview_width: HtmlPreviewWidth,
    pub environment_identification: EnvironmentIdentification,
    pub thread_items: BTreeMap<String, bool>,
    pub thread_usage_flag: bool,
    pub thread_order: Vec<String>,
    pub sidebar_row_layout: SidebarRowLayout,
}

impl RuntimeAppearance {
    pub fn item_on(&self, item: &ThreadItem) -> bool {
        self.thread_items.get(item.key).copied().unwrap_or_else(|| {
            if item.follows_usage_flag {
                self.thread_usage_flag
            } else if item.key == "repositories" {
                self.thread_items.get("gitActions").copied().unwrap_or(true)
            } else {
                item.default_visible
            }
        })
    }
}

static RUNTIME: OnceLock<RwLock<Arc<RuntimeAppearance>>> = OnceLock::new();

pub fn runtime() -> Arc<RuntimeAppearance> {
    let cell =
        RUNTIME.get_or_init(|| RwLock::new(Arc::new(runtime_from(&AppearanceSettings::load()))));
    cell.read()
        .map(|runtime| runtime.clone())
        .unwrap_or_else(|_| Arc::new(runtime_from(&AppearanceSettings::load())))
}

fn runtime_from(settings: &AppearanceSettings) -> RuntimeAppearance {
    RuntimeAppearance {
        chat_width: settings.chat_width,
        html_preview_width: settings.html_preview_width,
        environment_identification: settings.environment_identification,
        thread_items: settings.thread_items.clone(),
        thread_usage_flag: settings.thread_usage_flag,
        thread_order: settings.thread_order.clone(),
        sidebar_row_layout: settings.sidebar_row_layout.clone(),
    }
}

fn publish_runtime(settings: &AppearanceSettings) {
    let cell = RUNTIME.get_or_init(|| RwLock::new(Arc::new(runtime_from(settings))));
    if let Ok(mut runtime) = cell.write() {
        *runtime = Arc::new(runtime_from(settings));
    }
}

/// `Math.round`-free stepping: the value under `ratio` (0 to 1) of a slider, snapped to a step.
pub fn slide_value(range: Slide, ratio: f32) -> u32 {
    let ratio = ratio.clamp(0., 1.);
    let steps = ((range.max - range.min) / range.step) as f32;
    range.min + (ratio * steps).round() as u32 * range.step
}

/// `appearanceMode` of the web theme store.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColorMode {
    System,
    Light,
    Dark,
}

impl ColorMode {
    pub const ALL: [Self; 3] = [Self::System, Self::Light, Self::Dark];

    pub fn wire(self) -> &'static str {
        match self {
            Self::System => "system",
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::System => "System",
            Self::Light => "Light",
            Self::Dark => "Dark",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.wire() == value)
    }
}

/// The built-in themes, in the web's card order (T3 Code first, then `BUILT_IN_THEMES`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeId {
    Default,
    T3Chat,
    Grove,
    Ocean,
    Ember,
    Iris,
}

/// A palette color: an sRGB hex, or the OKLCH triple the web themes are written in.
#[derive(Clone, Copy, Debug)]
pub enum Paint {
    Hex(u32),
    Oklch(f32, f32, f32),
}

impl Paint {
    /// sRGB, each channel 0 to 1.
    pub fn rgb(self) -> [f32; 3] {
        match self {
            Self::Hex(hex) => [
                ((hex >> 16) & 0xff) as f32 / 255.,
                ((hex >> 8) & 0xff) as f32 / 255.,
                (hex & 0xff) as f32 / 255.,
            ],
            Self::Oklch(l, c, h) => oklch_to_srgb(l, c, h),
        }
    }

    #[cfg(test)]
    fn hex(self) -> u32 {
        let [r, g, b] = self.rgb();
        let byte = |v: f32| (v.clamp(0., 1.) * 255.).round() as u32;
        byte(r) << 16 | byte(g) << 8 | byte(b)
    }
}

/// OKLCH to gamma-encoded sRGB, clipped to the gamut (CSS Color 4 without gamut mapping).
pub fn oklch_to_srgb(l: f32, c: f32, h: f32) -> [f32; 3] {
    let (sin, cos) = h.to_radians().sin_cos();
    oklab_to_srgb([l, c * cos, c * sin])
}

/// OKLab to gamma-encoded sRGB, clipped to the gamut.
pub fn oklab_to_srgb([l, a, b]: [f32; 3]) -> [f32; 3] {
    let lms = [
        l + 0.396_337_78 * a + 0.215_803_76 * b,
        l - 0.105_561_346 * a - 0.063_854_17 * b,
        l - 0.089_484_18 * a - 1.291_485_5 * b,
    ]
    .map(|v| v * v * v);
    let linear = [
        4.076_741_7 * lms[0] - 3.307_711_6 * lms[1] + 0.230_969_93 * lms[2],
        -1.268_438 * lms[0] + 2.609_757_4 * lms[1] - 0.341_319_4 * lms[2],
        -0.004_196_086_3 * lms[0] - 0.703_418_6 * lms[1] + 1.707_614_7 * lms[2],
    ];
    linear.map(|v| {
        let v = v.clamp(0., 1.);
        if v <= 0.003_130_8 {
            12.92 * v
        } else {
            1.055 * v.powf(1. / 2.4) - 0.055
        }
    })
}

/// Gamma-encoded sRGB to OKLab.
pub fn srgb_to_oklab(rgb: [f32; 3]) -> [f32; 3] {
    let [r, g, b] = rgb.map(|v| {
        if v <= 0.040_45 {
            v / 12.92
        } else {
            ((v + 0.055) / 1.055).powf(2.4)
        }
    });
    let l = (0.412_221_47 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    [
        0.210_454_26 * l + 0.793_617_8 * m - 0.004_072_047 * s,
        1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s,
        0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s,
    ]
}

/// `color-mix(in oklab, from, to weight)`: `weight` of `from` over the rest of `to`.
pub fn mix_oklab(from: [f32; 3], to: [f32; 3], weight: f32) -> [f32; 3] {
    let (a, b) = (srgb_to_oklab(from), srgb_to_oklab(to));
    oklab_to_srgb(std::array::from_fn(|i| {
        a[i] * weight + b[i] * (1. - weight)
    }))
}

/// The three roles a theme orb paints from (`THEME_PREVIEW_RENDER_SPECS`): the canvas it tints,
/// the accent that fills it, and the message action that glows opposite.
#[derive(Clone, Copy, Debug)]
pub struct OrbPalette {
    pub canvas: Paint,
    pub accent: Paint,
    pub action: Paint,
}

/// The extra roles `ThemeWireframePane` paints besides the orb's canvas and action.
#[derive(Clone, Copy, Debug)]
pub struct WireRoles {
    pub sidebar: Paint,
    pub surface: Paint,
    pub accent_surface: Paint,
    pub message_surface: Paint,
}

const fn roles(
    sidebar: [f32; 3],
    surface: [f32; 3],
    accent_surface: [f32; 3],
    message_surface: [f32; 3],
) -> WireRoles {
    WireRoles {
        sidebar: Paint::Oklch(sidebar[0], sidebar[1], sidebar[2]),
        surface: Paint::Oklch(surface[0], surface[1], surface[2]),
        accent_surface: Paint::Oklch(accent_surface[0], accent_surface[1], accent_surface[2]),
        message_surface: Paint::Oklch(message_surface[0], message_surface[1], message_surface[2]),
    }
}

const fn hex_roles(
    sidebar: u32,
    surface: u32,
    accent_surface: u32,
    message_surface: u32,
) -> WireRoles {
    WireRoles {
        sidebar: Paint::Hex(sidebar),
        surface: Paint::Hex(surface),
        accent_surface: Paint::Hex(accent_surface),
        message_surface: Paint::Hex(message_surface),
    }
}

const fn hex_orb(canvas: u32, accent: u32, action: u32) -> OrbPalette {
    OrbPalette {
        canvas: Paint::Hex(canvas),
        accent: Paint::Hex(accent),
        action: Paint::Hex(action),
    }
}

const fn orb(canvas: [f32; 3], accent: [f32; 3], action: [f32; 3]) -> OrbPalette {
    OrbPalette {
        canvas: Paint::Oklch(canvas[0], canvas[1], canvas[2]),
        accent: Paint::Oklch(accent[0], accent[1], accent[2]),
        action: Paint::Oklch(action[0], action[1], action[2]),
    }
}

impl ThemeId {
    pub const ALL: [Self; 6] = [
        Self::Default,
        Self::T3Chat,
        Self::Grove,
        Self::Ocean,
        Self::Ember,
        Self::Iris,
    ];

    pub fn wire(self) -> &'static str {
        match self {
            Self::Default => "default",
            Self::T3Chat => "t3-chat",
            Self::Grove => "grove",
            Self::Ocean => "ocean",
            Self::Ember => "ember",
            Self::Iris => "iris",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Default => "T3 Code",
            Self::T3Chat => "T3 Chat",
            Self::Grove => "Grove",
            Self::Ocean => "Ocean",
            Self::Ember => "Ember",
            Self::Iris => "Iris",
        }
    }

    pub fn from_wire(value: &str) -> Option<Self> {
        Self::ALL.iter().copied().find(|v| v.wire() == value)
    }

    /// The wireframe roles for one half (themePalettes.ts, `getThemeCardDefinition`).
    pub fn roles(self, dark: bool) -> WireRoles {
        match (self, dark) {
            (Self::Default, false) => hex_roles(0xfafafa, 0xffffff, 0xf4f4f5, 0xe4e4e7),
            (Self::Default, true) => hex_roles(0x0f0f10, 0x121212, 0x27272a, 0x27272a),
            (Self::T3Chat, false) => roles(
                [0.928886, 0.031178, 322.592],
                [0.971835, 0.012884, 321.894],
                [0.939552, 0.024286, 321.664],
                [0.926746, 0.037898, 332.6],
            ),
            (Self::T3Chat, true) => roles(
                [0.185778, 0.019368, 322.159],
                [0.267101, 0.02016, 311.799],
                [0.364912, 0.050794, 308.491],
                [0.273791, 0.025541, 309.079],
            ),
            (Self::Grove, false) => roles(
                [0.936464, 0.014601, 163.554],
                [0.972369, 0.005497, 157.15],
                [0.909438, 0.021521, 164.612],
                [0.891377, 0.026164, 164.929],
            ),
            (Self::Grove, true) => roles(
                [0.309925, 0.032827, 160.944],
                [0.260865, 0.02152, 162.75],
                [0.437021, 0.060312, 158.962],
                [0.470111, 0.067221, 158.676],
            ),
            (Self::Ocean, false) => roles(
                [0.939254, 0.01193, 241.729],
                [0.974199, 0.002856, 241.597],
                [0.91295, 0.018827, 241.836],
                [0.895373, 0.023469, 241.913],
            ),
            (Self::Ocean, true) => roles(
                [0.290387, 0.032043, 247.274],
                [0.242641, 0.024125, 250.573],
                [0.413315, 0.051874, 243.855],
                [0.445224, 0.056936, 243.413],
            ),
            (Self::Ember, false) => roles(
                [0.942267, 0.01151, 50.785],
                [0.976527, 0.002685, 60.725],
                [0.916502, 0.01832, 49.597],
                [0.899296, 0.022939, 49.163],
            ),
            (Self::Ember, true) => roles(
                [0.293349, 0.029554, 46.882],
                [0.245899, 0.019144, 42.044],
                [0.416048, 0.055354, 50.484],
                [0.447961, 0.061874, 50.849],
            ),
            (Self::Iris, false) => roles(
                [0.941387, 0.014687, 300.474],
                [0.976531, 0.003855, 303.226],
                [0.914882, 0.022965, 299.986],
                [0.897143, 0.028558, 299.758],
            ),
            (Self::Iris, true) => roles(
                [0.266743, 0.044689, 294.138],
                [0.225975, 0.031062, 293.741],
                [0.372436, 0.07841, 294.204],
                [0.399975, 0.086965, 294.177],
            ),
        }
    }

    /// The orb colors for one half (themePalettes.ts).
    pub fn orb(self, dark: bool) -> OrbPalette {
        match (self, dark) {
            (Self::Default, false) => hex_orb(0xfcfcfc, 0xf4f4f5, 0x4f46e5),
            (Self::Default, true) => hex_orb(0x0a0a0a, 0x1c1c1f, 0x8b9cff),
            (Self::T3Chat, false) => orb(
                [0.982446, 0.010114, 325.653],
                [0.591646, 0.217985, 0.584],
                [0.591646, 0.217985, 0.584],
            ),
            (Self::T3Chat, true) => orb(
                [0.22813, 0.020366, 307.469],
                [0.460685, 0.185347, 4.099],
                [0.460685, 0.185347, 4.099],
            ),
            (Self::Grove, false) => orb(
                [0.972369, 0.005497, 157.15],
                [0.523295, 0.112292, 158.089],
                [0.535028, 0.106403, 77.549],
            ),
            (Self::Grove, true) => orb(
                [0.260865, 0.02152, 162.75],
                [0.796228, 0.133058, 157.319],
                [0.791603, 0.129713, 83.299],
            ),
            (Self::Ocean, false) => orb(
                [0.974199, 0.002856, 241.597],
                [0.536684, 0.120219, 247.01],
                [0.493961, 0.08175, 201.584],
            ),
            (Self::Ocean, true) => orb(
                [0.242641, 0.024125, 250.573],
                [0.758933, 0.105833, 241.548],
                [0.793363, 0.105022, 199.893],
            ),
            (Self::Ember, false) => orb(
                [0.976527, 0.002685, 60.725],
                [0.552831, 0.129438, 44.656],
                [0.516323, 0.161628, 24.82],
            ),
            (Self::Ember, true) => orb(
                [0.245899, 0.019144, 42.044],
                [0.762174, 0.124117, 52.082],
                [0.747955, 0.135578, 29.432],
            ),
            (Self::Iris, false) => orb(
                [0.976531, 0.003855, 303.226],
                [0.525348, 0.15373, 294.176],
                [0.516084, 0.185229, 340.776],
            ),
            (Self::Iris, true) => orb(
                [0.225975, 0.031062, 293.741],
                [0.671712, 0.169136, 293.929],
                [0.789904, 0.130063, 337.621],
            ),
        }
    }
}

/// The color mode and the two theme halves; light and dark each name their own theme. A half can
/// name a built-in (`light`/`dark`) or an installed custom theme (`light_custom`/`dark_custom`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ThemeChoice {
    pub mode: ColorMode,
    pub light: ThemeId,
    pub dark: ThemeId,
    pub light_custom: Option<String>,
    pub dark_custom: Option<String>,
}

impl Default for ThemeChoice {
    fn default() -> Self {
        Self {
            mode: ColorMode::System,
            light: ThemeId::Default,
            dark: ThemeId::Default,
            light_custom: None,
            dark_custom: None,
        }
    }
}

impl ThemeChoice {
    const FILE: &'static str = "appearance-theme.json";

    /// The halves a theme owns, light first (`pickedModesFor`).
    #[cfg(test)]
    pub fn picked(&self, id: ThemeId) -> (bool, bool) {
        (
            self.light == id && self.light_custom.is_none(),
            self.dark == id && self.dark_custom.is_none(),
        )
    }

    pub fn picked_id(&self, id: &str) -> (bool, bool) {
        (self.light_id() == id, self.dark_id() == id)
    }

    pub fn light_id(&self) -> &str {
        self.light_custom.as_deref().unwrap_or(self.light.wire())
    }

    pub fn dark_id(&self) -> &str {
        self.dark_custom.as_deref().unwrap_or(self.dark.wire())
    }

    /// A card sets both halves (`persistTheme`).
    pub fn pick_both(&mut self, id: ThemeId) {
        self.light = id;
        self.dark = id;
        self.light_custom = None;
        self.dark_custom = None;
    }

    pub fn pick_half(&mut self, id: ThemeId, dark: bool) {
        if dark {
            self.dark = id;
            self.dark_custom = None;
        } else {
            self.light = id;
            self.light_custom = None;
        }
    }

    /// A custom card sets both halves, or one half from its orb.
    pub fn pick_id(&mut self, id: &str, dark: Option<bool>) {
        if let Some(builtin) = ThemeId::from_wire(id) {
            match dark {
                Some(dark) => self.pick_half(builtin, dark),
                None => self.pick_both(builtin),
            }
            return;
        }
        if !crate::settings_themes::is_valid_theme_id(id) {
            return;
        }
        match dark {
            Some(true) => self.dark_custom = Some(id.to_owned()),
            Some(false) => self.light_custom = Some(id.to_owned()),
            None => {
                self.light_custom = Some(id.to_owned());
                self.dark_custom = Some(id.to_owned());
            }
        }
    }

    pub fn parse(text: &str) -> Option<Self> {
        let value: Value = serde_json::from_str(text).ok()?;
        let object = value.as_object()?;
        let d = Self::default();
        let half = |key: &str, fallback: ThemeId| {
            object
                .get("themeHalves")
                .and_then(|halves| halves.get(key))
                .and_then(Value::as_str)
                .map(|id| match ThemeId::from_wire(id) {
                    Some(builtin) => (builtin, None),
                    None if crate::settings_themes::is_valid_theme_id(id) => {
                        (fallback, Some(id.to_owned()))
                    }
                    None => (fallback, None),
                })
                .unwrap_or((fallback, None))
        };
        let (light, light_custom) = half("light", d.light);
        let (dark, dark_custom) = half("dark", d.dark);
        Some(Self {
            mode: object
                .get("appearanceMode")
                .and_then(Value::as_str)
                .and_then(ColorMode::from_wire)
                .unwrap_or(d.mode),
            light,
            dark,
            light_custom,
            dark_custom,
        })
    }

    pub fn to_json(&self) -> String {
        json!({
            "appearanceMode": self.mode.wire(),
            "themeHalves": { "light": self.light_id(), "dark": self.dark_id() },
        })
        .to_string()
    }

    fn path() -> Option<PathBuf> {
        crate::settings::DeviceSettings::path().map(|path| path.with_file_name(Self::FILE))
    }

    pub fn load() -> Self {
        Self::path()
            .and_then(|path| std::fs::read_to_string(path).ok())
            .and_then(|text| Self::parse(&text))
            .unwrap_or_default()
    }

    pub fn save(&self) {
        if let Some(path) = Self::path() {
            let _ = std::fs::write(path, self.to_json());
        }
    }
}

const fn item(id: &'static str, title: &'static str, terms: &'static str) -> SearchItem {
    SearchItem {
        id,
        title,
        section: Section::Appearance,
        terms,
        desktop_only: false,
    }
}

/// The Appearance `searchableSetting` entries for these sections (settingsSearch.ts), in the
/// web's order. Typography's come from its own module.
pub const APPEARANCE_ITEMS: &[SearchItem] = &[
    item(
        "color-scheme",
        "Color scheme",
        "appearance light dark system mode",
    ),
    item("theme", "Themes", "appearance colors palette custom import"),
    item(
        "setting-appearance-contrast",
        "Contrast",
        "colors borders interface",
    ),
    item(
        "setting-glass-opacity",
        "Glass opacity",
        "transparent transparency solid menus dialogs composer",
    ),
    item(
        "chat-width",
        "Chat width",
        "wide full width column layout messages composer monitor",
    ),
    item(
        "html-preview-width",
        "HTML preview width",
        "wide full width inline page render chart dashboard artifact centered",
    ),
    item(
        "thread-details-items",
        "Thread details",
        "customize show hide panel card environment editor scripts branch pull request repositories git changes servers automations lineage side chats tasks usage limits 5 hour weekly quota tokens context window machine load",
    ),
    item(
        "sidebar-row-layout",
        "Sidebar thread rows",
        "customize layout sidebar thread row card line branch worktree environment machine project pull request issues terminals agents hide move",
    ),
    item(
        "effort-display",
        "Effort display",
        "reasoning effort thinking bars graph word label level composer",
    ),
    item(
        "math-rendering",
        "Render math",
        "latex tex katex equations formulas markdown",
    ),
    item("panel-animations", "Panel animations", ""),
    item(
        "environment-identification",
        "Environment identification",
        "dev nightly latest channel artwork pill label hide none",
    ),
    item("composer-context", "Composer context", ""),
];

/// The search ids that live under the Advanced disclosure.
pub fn is_advanced(id: &str) -> bool {
    matches!(
        id,
        "panel-animations" | "environment-identification" | "composer-context"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::search;

    #[test]
    fn defaults_match_the_contract() {
        let d = AppearanceSettings::default();
        assert_eq!(
            (d.contrast, d.glass_opacity, d.panel_animation_ms),
            (100, 80, 0)
        );
        assert_eq!(d.items_on(), 11);
        assert!(!d.items_changed());
        assert_eq!(d.html_preview_width, HtmlPreviewWidth::Chat);
        assert!(d.sidebar_row_layout.is_default());
    }

    #[test]
    fn parse_falls_back_per_key_and_rejects_off_step_numbers() {
        let text = r#"{"settings":{"appearanceContrast":120,"glassOpacity":42,"chatWidth":"full","htmlPreviewWidth":"wide","effortDisplay":"nope","panelAnimationDurationMs":400,"environmentIdentificationMode":"pill","mathRenderingEnabled":true}}"#;
        let s = AppearanceSettings::parse(text).unwrap();
        assert_eq!(s.contrast, 120);
        assert_eq!(s.glass_opacity, 80);
        assert_eq!(s.chat_width, ChatWidth::Full);
        assert_eq!(s.effort_display, EffortDisplay::Label);
        assert_eq!(s.panel_animation_ms, 400);
        assert_eq!(
            s.environment_identification,
            EnvironmentIdentification::Pill
        );
        assert_eq!(s.html_preview_width, HtmlPreviewWidth::Wide);
        assert!(s.math_rendering);
        let invalid = AppearanceSettings::parse(r#"{"htmlPreviewWidth":"huge"}"#).unwrap();
        assert_eq!(invalid.html_preview_width, HtmlPreviewWidth::Chat);
        assert!(AppearanceSettings::parse("[]").is_none());
    }

    #[test]
    fn html_preview_width_matches_the_web_lane() {
        use HtmlPreviewWidth::*;
        assert_eq!(Chat.resolve(736., 2000.), 736.);
        assert_eq!(Wide.resolve(736., 2000.), 1152.);
        assert_eq!(Full.resolve(736., 2000.), 2000.);
        assert_eq!(Wide.resolve(736., 1000.), 1000.);
        assert_eq!(Wide.resolve(1200., 2000.), 1200.);
        assert_eq!(Full.resolve(1200., 2000.), 2000.);
        assert_eq!(Chat.resolve(736., 600.), 600.);
    }

    #[test]
    fn html_preview_lane_follows_the_chat_width() {
        use ChatWidth::{Comfortable, Full as ChatFull, Wide as ChatWide};
        use HtmlPreviewWidth::{Chat, Full, Wide};
        assert_eq!(Chat.lane_max(Comfortable), Some(736.));
        assert_eq!(Chat.lane_max(ChatWide), Some(1152.));
        assert_eq!(Chat.lane_max(ChatFull), None);
        assert_eq!(Wide.lane_max(Comfortable), Some(1152.));
        assert_eq!(Wide.lane_max(ChatWide), Some(1152.));
        assert_eq!(Wide.lane_max(ChatFull), None);
        assert_eq!(Full.lane_max(Comfortable), None);
        assert_eq!(Full.lane_max(ChatFull), None);
    }

    #[test]
    fn chat_width_matches_the_web_lane() {
        use ChatWidth::*;
        assert_eq!(Comfortable.resolve(2000.), 736.);
        assert_eq!(Wide.resolve(2000.), 1152.);
        assert_eq!(Full.resolve(2000.), 2000.);
        assert_eq!(Wide.resolve(1000.), 1000.);
        assert_eq!(Comfortable.resolve(600.), 600.);
        assert_eq!(Full.resolve(0.), 0.);
        assert_eq!(Comfortable.lane_max(), Some(736.));
        assert_eq!(Wide.lane_max(), Some(1152.));
        assert_eq!(Full.lane_max(), None);
    }

    #[test]
    fn thread_items_store_only_non_defaults_and_follow_the_usage_flag() {
        let mut s = AppearanceSettings::default();
        let usage = &THREAD_ITEMS[12];
        let changes = &THREAD_ITEMS[6];
        s.set_item(usage, true);
        s.set_item(changes, false);
        assert_eq!(s.thread_items.len(), 2);
        assert_eq!(s.items_on(), 11);
        s.set_item(usage, false);
        s.set_item(changes, true);
        assert!(s.thread_items.is_empty());

        s.thread_usage_flag = true;
        assert!(s.item_on(usage) && s.item_on(&THREAD_ITEMS[13]));
        assert_eq!(s.items_on(), 13);
        s.reset_items();
        assert_eq!(s.items_on(), 11);
    }

    #[test]
    fn thread_order_and_sidebar_layout_round_trip() {
        let mut s = AppearanceSettings::default();
        s.move_item(&THREAD_ITEMS[0], 1);
        assert!(!s.order_is_default());
        s.sidebar_row_layout =
            s.sidebar_row_layout
                .move_token("branch", sidebar_row_layout::Line::Bottom, usize::MAX);
        let out = s.to_json(Some(r#"{"settings":{"timestampFormat":"24-hour"}}"#));
        let value: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["settings"]["threadDetailsOrder"][0], "openIn");
        assert_eq!(
            value["settings"]["sidebarRowLayout"]["bottom"]
                .as_array()
                .unwrap()
                .last()
                .unwrap(),
            "branch:wide"
        );
        assert_eq!(AppearanceSettings::parse(&out), Some(s));
    }

    #[test]
    fn save_keeps_foreign_keys_and_round_trips() {
        let mut s = AppearanceSettings {
            chat_width: ChatWidth::Wide,
            html_preview_width: HtmlPreviewWidth::Full,
            ..AppearanceSettings::default()
        };
        s.set_item(&THREAD_ITEMS[0], false);
        let out = s.to_json(Some(r#"{"settings":{"timestampFormat":"24-hour"}}"#));
        let value: Value = serde_json::from_str(&out).unwrap();
        assert_eq!(value["settings"]["timestampFormat"], "24-hour");
        assert_eq!(
            value["settings"]["threadDetailsItems"]["environment"],
            false
        );
        assert_eq!(value["settings"]["htmlPreviewWidth"], "full");
        assert_eq!(AppearanceSettings::parse(&out), Some(s));
    }

    #[test]
    fn slider_snaps_to_steps() {
        assert_eq!(slide_value(CONTRAST, 0.), 50);
        assert_eq!(slide_value(CONTRAST, 1.), 200);
        assert_eq!(slide_value(CONTRAST, 1. / 3.), 100);
        assert_eq!(slide_value(PANEL_MS, 0.51), 200);
        assert_eq!(slide_value(GLASS, 2.), 100);
    }

    #[test]
    fn oklch_matches_known_colors() {
        assert_eq!(Paint::Oklch(1., 0., 0.).hex(), 0xffffff);
        assert_eq!(Paint::Oklch(0., 0., 0.).hex(), 0x000000);
        // oklch(0.628 0.2577 29.23) is sRGB red.
        assert_eq!(
            Paint::Oklch(0.627_955, 0.257_683, 29.233_89).hex(),
            0xff0000
        );
        assert_eq!(Paint::Hex(0x4f46e5).hex(), 0x4f46e5);
    }

    #[test]
    fn theme_choice_follows_the_web_semantics() {
        let mut t = ThemeChoice::default();
        assert_eq!(t.picked(ThemeId::Default), (true, true));
        t.pick_both(ThemeId::Grove);
        t.pick_half(ThemeId::Iris, true);
        assert_eq!(t.picked(ThemeId::Grove), (true, false));
        assert_eq!(t.picked(ThemeId::Iris), (false, true));
        t.mode = ColorMode::Dark;
        assert_eq!(ThemeChoice::parse(&t.to_json()), Some(t));
        assert_eq!(ThemeChoice::parse("{}"), Some(ThemeChoice::default()));

        let mut custom = ThemeChoice::default();
        custom.pick_id("rosewood", None);
        assert_eq!(custom.light_id(), "rosewood");
        assert_eq!(custom.dark_id(), "rosewood");
        assert_eq!(custom.picked_id("rosewood"), (true, true));
        assert_eq!(ThemeChoice::parse(&custom.to_json()), Some(custom.clone()));
        custom.pick_id("grove", Some(false));
        assert_eq!(custom.light_id(), "grove");
        assert_eq!(custom.dark_id(), "rosewood");
        assert_eq!(ThemeChoice::parse(&custom.to_json()), Some(custom));
    }

    #[test]
    fn items_are_searchable() {
        assert!(
            APPEARANCE_ITEMS
                .iter()
                .all(|i| i.section == Section::Appearance)
        );
        assert_eq!(
            search("latex", APPEARANCE_ITEMS).first().map(|i| i.id),
            Some("math-rendering")
        );
        assert!(is_advanced("composer-context") && !is_advanced("chat-width"));
    }
}
