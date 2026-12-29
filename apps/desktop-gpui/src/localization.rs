//! Runtime UI translations from the web client's existing General Translation catalogs.
//!
//! The catalogs are keyed by the hash of their English source. Native does not run the GT
//! compiler, so this module indexes each catalog by its English text. Sources that occur with
//! different contextual translations stay in English unless a caller names the catalog key.

use crate::settings::{LANGUAGES, Language};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{OnceLock, RwLock};

#[cfg(test)]
use std::cell::Cell;

const DEFAULT_LOCALE: &str = "en";
// Native-only controls have no source in the generated web catalogs.
const NATIVE_SETTINGS: &str = include_str!("localization/settings.json");

const CATALOGS: &[(&str, &str)] = &[
    (
        "en",
        include_str!("../../web/src/i18n/translations/en.json"),
    ),
    (
        "de",
        include_str!("../../web/src/i18n/translations/de.json"),
    ),
    (
        "es",
        include_str!("../../web/src/i18n/translations/es.json"),
    ),
    (
        "fr",
        include_str!("../../web/src/i18n/translations/fr.json"),
    ),
    (
        "ja",
        include_str!("../../web/src/i18n/translations/ja.json"),
    ),
    (
        "ko",
        include_str!("../../web/src/i18n/translations/ko.json"),
    ),
    (
        "pl",
        include_str!("../../web/src/i18n/translations/pl.json"),
    ),
    (
        "pt-BR",
        include_str!("../../web/src/i18n/translations/pt-BR.json"),
    ),
    (
        "ru",
        include_str!("../../web/src/i18n/translations/ru.json"),
    ),
    (
        "sv",
        include_str!("../../web/src/i18n/translations/sv.json"),
    ),
    (
        "zh",
        include_str!("../../web/src/i18n/translations/zh.json"),
    ),
];

#[derive(Clone, Debug)]
enum Part {
    Literal(String),
    Variable(String),
    Slot(usize),
    Group(Vec<Part>),
    Select(Choice),
    Plural(Choice),
}

#[derive(Clone, Debug)]
struct Choice {
    variable: String,
    cases: Vec<(String, Vec<Part>)>,
}

#[derive(Clone, Debug)]
enum Message {
    Text(String),
    Template(Vec<Part>),
}

impl Message {
    fn as_simple(&self) -> Option<&str> {
        match self {
            Self::Text(source) => Some(source),
            Self::Template(parts) => match parts.as_slice() {
                [Part::Literal(source)] => Some(source),
                _ => None,
            },
        }
    }

    fn render(
        &self,
        locale: &str,
        variables: &[(&str, &str)],
        slots: &[&str],
        counts: &[(&str, u64)],
        selections: &[(&str, &str)],
    ) -> Option<String> {
        let parts = match self {
            Self::Text(source) => return Some(source.clone()),
            Self::Template(parts) => parts,
        };
        render_parts(parts, locale, variables, slots, counts, selections)
    }
}

#[derive(Debug)]
struct Catalog {
    by_source: HashMap<String, String>,
    by_key: HashMap<String, Message>,
}

fn catalog(locale: &str) -> &'static Catalog {
    find_catalog(locale).unwrap_or_else(|| find_catalog(DEFAULT_LOCALE).expect("English catalog"))
}

fn find_catalog(locale: &str) -> Option<&'static Catalog> {
    static CATALOGS_BY_LOCALE: OnceLock<HashMap<&'static str, Catalog>> = OnceLock::new();
    CATALOGS_BY_LOCALE
        .get_or_init(|| {
            let native: HashMap<&str, HashMap<&str, &str>> =
                serde_json::from_str(NATIVE_SETTINGS).expect("native Settings translations");
            let english = parse(DEFAULT_LOCALE);
            let mut by_source_keys: HashMap<&str, Vec<&str>> = HashMap::new();
            for (key, message) in &english {
                if let Some(source) = message.as_simple() {
                    by_source_keys.entry(source).or_default().push(key.as_str());
                }
            }
            let mut catalogs = HashMap::new();
            for (locale, _) in CATALOGS {
                let by_key = parse(locale);
                let mut by_source = HashMap::new();
                if *locale != DEFAULT_LOCALE {
                    for (&source, translations) in &native {
                        if let Some(&translation) = translations.get(locale) {
                            by_source.insert(source.to_owned(), translation.to_owned());
                        }
                    }
                    for (source, keys) in &by_source_keys {
                        let mut translations = keys
                            .iter()
                            .filter_map(|key| by_key.get(*key))
                            .filter_map(Message::as_simple)
                            .filter(|value| !value.is_empty())
                            .collect::<Vec<_>>();
                        translations.sort();
                        translations.dedup();
                        if let [translation] = translations.as_slice() {
                            by_source.insert((*source).to_owned(), (*translation).to_owned());
                        }
                    }
                }
                catalogs.insert(*locale, Catalog { by_source, by_key });
            }
            catalogs
        })
        .get(locale)
}

fn parse(locale: &str) -> HashMap<String, Message> {
    let json = CATALOGS
        .iter()
        .find(|(candidate, _)| *candidate == locale)
        .map(|(_, json)| *json)
        .unwrap_or("{}");
    serde_json::from_str::<HashMap<String, Value>>(json)
        .unwrap_or_default()
        .into_iter()
        .filter_map(|(key, value)| Some((key, parse_message(&value)?)))
        .collect()
}

fn parse_message(value: &Value) -> Option<Message> {
    if let Some(source) = value.as_str() {
        return Some(Message::Text(source.to_owned()));
    }
    Some(Message::Template(parse_parts(value.as_array()?)?))
}

fn parse_parts(values: &[Value]) -> Option<Vec<Part>> {
    values.iter().map(parse_part).collect()
}

fn parse_part(value: &Value) -> Option<Part> {
    if let Some(literal) = value.as_str() {
        return Some(Part::Literal(literal.to_owned()));
    }
    if let Some(values) = value.as_array() {
        if let [name] = values.as_slice()
            && let Some(name) = name.as_str()
        {
            return Some(Part::Variable(name.to_owned()));
        }
        if let [name, kind, cases] = values.as_slice()
            && let Some(name) = name.as_str()
            && let Some(kind) = kind.as_str()
        {
            let choice = Choice {
                variable: name.to_owned(),
                cases: parse_cases(cases)?,
            };
            return match kind {
                "select" => Some(Part::Select(choice)),
                "plural" => Some(Part::Plural(choice)),
                _ => None,
            };
        }
        return None;
    }
    if let Some(object) = value.as_object() {
        if let Some(literal) = object.get("c").and_then(Value::as_str) {
            return Some(Part::Literal(literal.to_owned()));
        }
        if let Some(content) = object.get("c") {
            if let Some(children) = content.as_array() {
                return parse_parts(children).map(Part::Group);
            }
            return parse_part(content);
        }
        if let (Some(index), Some(_)) = (
            object.get("i").and_then(Value::as_u64),
            object
                .get("v")
                .or_else(|| object.get("t"))
                .and_then(Value::as_str),
        ) {
            return Some(Part::Slot(usize::try_from(index).ok()?));
        }
    }
    None
}

fn parse_cases(value: &Value) -> Option<Vec<(String, Vec<Part>)>> {
    value
        .as_object()?
        .iter()
        .map(|(case, message)| Some((case.clone(), parse_case(message)?)))
        .collect()
}

fn parse_case(value: &Value) -> Option<Vec<Part>> {
    if let Some(literal) = value.as_str() {
        return Some(vec![Part::Literal(literal.to_owned())]);
    }
    parse_parts(value.as_array()?)
}

fn render_parts(
    parts: &[Part],
    locale: &str,
    variables: &[(&str, &str)],
    slots: &[&str],
    counts: &[(&str, u64)],
    selections: &[(&str, &str)],
) -> Option<String> {
    let mut rendered = String::new();
    for part in parts {
        match part {
            Part::Literal(text) => rendered.push_str(text),
            Part::Variable(name) => {
                if let Some(value) = variables
                    .iter()
                    .find_map(|(key, value)| (*key == name).then_some(*value))
                {
                    rendered.push_str(value);
                } else {
                    let count = counts
                        .iter()
                        .find_map(|(key, value)| (*key == name).then_some(*value))?;
                    rendered.push_str(&count.to_string());
                }
            }
            Part::Slot(index) => rendered.push_str(slots.get(index.checked_sub(1)?)?),
            Part::Group(parts) => rendered.push_str(&render_parts(
                parts, locale, variables, slots, counts, selections,
            )?),
            Part::Select(choice) => {
                let selected = selections
                    .iter()
                    .find_map(|(key, value)| (*key == choice.variable).then_some(*value))?;
                let case = choice
                    .cases
                    .iter()
                    .find(|(case, _)| case.as_str() == selected)
                    .or_else(|| {
                        choice
                            .cases
                            .iter()
                            .find(|(case, _)| case.as_str() == "other")
                    })?;
                rendered.push_str(&render_parts(
                    &case.1, locale, variables, slots, counts, selections,
                )?);
            }
            Part::Plural(choice) => {
                let count = counts
                    .iter()
                    .find_map(|(key, value)| (*key == choice.variable).then_some(*value))
                    .or_else(|| {
                        variables
                            .iter()
                            .find_map(|(key, value)| (*key == choice.variable).then_some(*value))
                            .and_then(|value| value.parse().ok())
                    })?;
                let exact = format!("={count}");
                let category = plural_category(locale, count);
                let case = choice
                    .cases
                    .iter()
                    .find(|(case, _)| case.as_str() == exact)
                    .or_else(|| {
                        choice
                            .cases
                            .iter()
                            .find(|(case, _)| case.as_str() == category)
                    })
                    .or_else(|| {
                        choice
                            .cases
                            .iter()
                            .find(|(case, _)| case.as_str() == "other")
                    })?;
                rendered.push_str(&render_parts(
                    &case.1, locale, variables, slots, counts, selections,
                )?);
            }
        }
    }
    Some(rendered)
}

fn plural_category(locale: &str, count: u64) -> &'static str {
    match locale.split('-').next().unwrap_or(locale) {
        "ja" | "ko" | "zh" => "other",
        "fr" | "pt" => {
            if count <= 1 {
                "one"
            } else {
                "other"
            }
        }
        language @ ("ru" | "pl") => {
            let last_two = count % 100;
            let last = count % 10;
            if count == 1 || (language == "ru" && last == 1 && last_two != 11) {
                "one"
            } else if (2..=4).contains(&last) && !(12..=14).contains(&last_two) {
                "few"
            } else {
                "many"
            }
        }
        _ => {
            if count == 1 {
                "one"
            } else {
                "other"
            }
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct ActiveLocale {
    requested: Language,
    catalog_locale: String,
}

fn active() -> &'static RwLock<ActiveLocale> {
    static ACTIVE: OnceLock<RwLock<ActiveLocale>> = OnceLock::new();
    ACTIVE.get_or_init(|| {
        RwLock::new(ActiveLocale {
            requested: Language::DEFAULT,
            catalog_locale: DEFAULT_LOCALE.to_owned(),
        })
    })
}

#[cfg(test)]
thread_local! {
    static TEST_LOCALE: Cell<Option<&'static str>> = const { Cell::new(None) };
}

#[cfg(test)]
pub struct TestLocaleGuard(Option<&'static str>);

/// Overrides the catalog locale for this test thread only, so mounted language checks do not
/// race other GPUI tests.
#[cfg(test)]
pub fn test_locale(locale: &'static str) -> TestLocaleGuard {
    TestLocaleGuard(TEST_LOCALE.with(|current| current.replace(Some(locale))))
}

#[cfg(test)]
impl Drop for TestLocaleGuard {
    fn drop(&mut self) {
        TEST_LOCALE.with(|current| current.set(self.0));
    }
}

pub(crate) fn selected_locale() -> String {
    #[cfg(test)]
    if let Some(locale) = TEST_LOCALE.with(|current| current.get()) {
        return locale.to_owned();
    }
    current_locale()
}

/// Applies a saved language, using the host's locale list for System default and unknown values.
pub fn set_language(language: Language) {
    let system = sys_locale::get_locales().collect::<Vec<_>>();
    let catalog_locale = resolve_catalog_locale(language, &system);
    if let Ok(mut active) = active().write() {
        active.requested = language;
        active.catalog_locale = catalog_locale;
    }
}

pub fn current_locale() -> String {
    active()
        .read()
        .map(|active| active.catalog_locale.clone())
        .unwrap_or_else(|_| DEFAULT_LOCALE.to_owned())
}

// The web description also advertises modifier and middle clicks that GPUI doesn't handle.
pub fn side_thread_help() -> &'static str {
    match selected_locale().as_str() {
        "de" => {
            "Wo ein Klick einen Subagenten, einen Nebenchat oder einen Thread in einer verknüpften Umgebung öffnet."
        }
        "es" => {
            "Dónde se abre un subagente, un chat lateral o un hilo de un entorno vinculado al hacer clic."
        }
        "fr" => {
            "Où ouvrir un sous-agent, une discussion secondaire ou un fil d’un environnement lié lors d’un clic."
        }
        "ja" => {
            "クリックでサブエージェント、サイドチャット、リンクされた環境のスレッドを開く場所です。"
        }
        "ko" => {
            "하위 에이전트, 사이드 채팅 또는 연결된 환경의 스레드를 클릭할 때 열리는 위치입니다."
        }
        "pl" => {
            "Gdzie po kliknięciu otwiera się podagent, czat boczny lub wątek w połączonym środowisku."
        }
        "pt-BR" => {
            "Onde abrir um subagente, uma conversa lateral ou uma conversa de um ambiente vinculado ao clicar."
        }
        "ru" => "Где при нажатии открывается субагент, боковой чат или ветка из связанной среды.",
        "sv" => {
            "Var en underagent, en sidokonversation eller en tråd i en länkad miljö öppnas när du klickar."
        }
        "zh" => "点击时打开子代理、侧边聊天或关联环境中会话的位置。",
        _ => "Where a click opens a subagent, a side chat, or a thread on a linked environment.",
    }
}

// This native action creates an empty profile and has no equivalent in the web import wizard.
pub struct ProfileNameCopy {
    pub title: &'static str,
    pub description: &'static str,
    pub confirm: &'static str,
}

pub fn profile_name_copy() -> ProfileNameCopy {
    let (title, description, confirm) = match selected_locale().as_str() {
        "de" => (
            "Profilnamen kopieren",
            "Nur der Name wird kopiert. Melde dich im neuen Profil erneut bei Websites an.",
            "Leeres Profil erstellen",
        ),
        "es" => (
            "Copiar nombre del perfil",
            "Solo se copia el nombre. Vuelve a iniciar sesión en los sitios desde el nuevo perfil.",
            "Crear perfil vacío",
        ),
        "fr" => (
            "Copier le nom du profil",
            "Seul le nom est copié. Reconnectez-vous aux sites dans le nouveau profil.",
            "Créer un profil vide",
        ),
        "ja" => (
            "プロファイル名をコピー",
            "名前だけがコピーされます。新しいプロファイルで各サイトに再度ログインしてください。",
            "空のプロファイルを作成",
        ),
        "ko" => (
            "프로필 이름 복사",
            "이름만 복사됩니다. 새 프로필에서 사이트에 다시 로그인하세요.",
            "빈 프로필 만들기",
        ),
        "pl" => (
            "Kopiuj nazwę profilu",
            "Skopiowana zostanie tylko nazwa. Zaloguj się ponownie w witrynach w nowym profilu.",
            "Utwórz pusty profil",
        ),
        "pt-BR" => (
            "Copiar nome do perfil",
            "Só o nome será copiado. Entre novamente nos sites no novo perfil.",
            "Criar perfil vazio",
        ),
        "ru" => (
            "Копировать имя профиля",
            "Копируется только имя. В новом профиле заново войдите на сайты.",
            "Создать пустой профиль",
        ),
        "sv" => (
            "Kopiera profilnamn",
            "Bara namnet kopieras. Logga in på webbplatserna igen i den nya profilen.",
            "Skapa tom profil",
        ),
        "zh" => (
            "复制个人资料名称",
            "只会复制名称。请在新的个人资料中重新登录各个网站。",
            "创建空白个人资料",
        ),
        _ => (
            "Copy profile name",
            "Only the name is copied. Sign in to sites again in the new profile.",
            "Create empty profile",
        ),
    };
    ProfileNameCopy {
        title,
        description,
        confirm,
    }
}

/// The same words can have different meanings in chat, git and Settings.
pub fn settings_text(source: &str) -> String {
    let key = match source {
        "About" => "b9048fe222bb7936",
        "Actions" => "b61178c878fa19de",
        "Add action" => "f551cf1d56d50a62",
        "Added" => "21e94917129d1ec8",
        "Advanced" => "caba0d2991f8a230",
        "Allowed" => "1c683ad0ce1116f0",
        "Approve" => "24cb27df6ff1c9fc",
        "Archive" => "3da73251e71a30f9",
        "Auto" => "575aecafdb7dbe30",
        "Automatic" => "7649181bd2173f19",
        "Back" => "dacf5e91681c0bf1",
        "Cancel" => "744985ab3a0d1e4e",
        "Checking…" => "fc05a3512bf05489",
        "Close" => "10da7d087cc8511f",
        "Connect" => "90f46dbf8782cfde",
        "Connecting" => "85d9772349b69d25",
        "Copy code" => "be77eeb30301c795",
        "Copy" => "ffd3cdd328e21c9d",
        "Custom" => "d292627e33bc2cc2",
        "Default" => "45c58c290029a7fc",
        "Delete" => "c6ab5df45811c818",
        "Desktop" => "06377b5d61f6e8ce",
        "Dismiss" => "a9c009ddc444e832",
        "Done" => "3289313a9cc92802",
        "Download" => "193d5c0bdab38589",
        "Failed" => "4de11659532e840c",
        "Finish later" => "dcd0fc3afe1b15d5",
        "From" => "e9f4c03a60bb16e0",
        "Headers" => "35acdd5b785b9f56",
        "Host" => "e147ee6a5a38e6cd",
        "In use" => "d6d44db75e57322b",
        "Install" => "5a7141d30e272792",
        "Link several…" => "8e3378b526d615f4",
        "Link" => "a8407ad2baaf4575",
        "Linked" => "84612fadbee54841",
        "Loading environments…" => "a59b0377be57a5a6",
        "Local" => "0462bb0803bc46c8",
        "Mixed" => "bb45f1f3e73b1a88",
        "Mobile" => "e7de4d2221b810ec",
        "Name" => "1381f649a54865d2",
        "Next" => "41f80cd5e5ee9ff2",
        "None" => "277c54422507ab47",
        "Off" => "dae732e30148d98c",
        "Open" => "6d55f7af5d5b5d2c",
        "Preview" => "40c823d072934fae",
        "Remove" => "9fcba6ab75be131d",
        "Reset all" => "fffe0c4762768026",
        "Reset to default" => "1ae0f59f32d82ff4",
        "Restarting…" => "336b538d6e55ed78",
        "Review" => "941b1f45b9de79b4",
        "Revoke" => "c3634a39f8c033a6",
        "Rotate" => "6402ef271989506f",
        "Scheduled tasks" => "c1d65ff684515b18",
        "Secret" => "5528dc2da8d80128",
        "Secrets" => "cb42df13dee0dc91",
        "Select all" => "9dd213c5175c8eca",
        "Select none" => "7a06c344a44a1337",
        "Setup" => "35ec87449559ba42",
        "Share" => "13488d9b83ff07dc",
        "Sharing & access" => "e3c934558953f8ae",
        "Show less" => "7c8d8879807f87f4",
        "Show more" => "c269e209043238c5",
        "Sign in" => "9a31e29d56f5ffe8",
        "Skipped" => "942cf8575f9f220f",
        "Snooze" => "487cb8e319034ca3",
        "Standard" => "d8b7199edb364a4e",
        "Start from remote" => "1e665270ce85b8a5",
        "Status" => "2ae162803828606a",
        "Stopped" => "dea79f0b74adaf77",
        "System" => "80015361e96c9fa9",
        "Test model" => "5d7351a5d05c8872",
        "Test" => "f7c3ae7a79ede728",
        "Tools" => "6d094f19f872ffda",
        "URL" => "6e7f53f8debf9323",
        "Unassigned" => "7189314b73d9fe61",
        "Unavailable" => "15166c1be00d83be",
        "Unknown" => "0591b6893eeba4d0",
        "Unsupported" => "3b7f35692d960ae2",
        "Update" => "b54d5742ca89d371",
        "Voice" => "c9fdb65e43b1029c",
        "Workflows" => "b43641ed4dc3539a",
        "default" => "6a328224de0502b9",
        _ => return text(source),
    };
    key_or_text(key, source)
}

/// Resolves a native English literal in the active catalog. Missing translations stay English.
pub fn text(source: &str) -> String {
    text_in(&selected_locale(), source)
}

fn text_in(locale: &str, source: &str) -> String {
    if locale == DEFAULT_LOCALE {
        return source.to_owned();
    }
    catalog(&locale)
        .by_source
        .get(source)
        .cloned()
        .unwrap_or_else(|| source.to_owned())
}

/// Resolves an explicit catalog key for short words whose contextual translations differ.
pub fn key(key: &str) -> String {
    key_in(&selected_locale(), key)
}

fn key_in(locale: &str, key: &str) -> String {
    format_in(locale, key, &[], &[]).unwrap_or_default()
}

fn format_in(
    locale: &str,
    key: &str,
    variables: &[(&str, &str)],
    slots: &[&str],
) -> Option<String> {
    render_in(locale, key, variables, slots, &[], &[])
}

fn render_in(
    locale: &str,
    key: &str,
    variables: &[(&str, &str)],
    slots: &[&str],
    counts: &[(&str, u64)],
    selections: &[(&str, &str)],
) -> Option<String> {
    find_catalog(locale)
        .and_then(|catalog| catalog.by_key.get(key))
        .and_then(|message| message.render(locale, variables, slots, counts, selections))
        .or_else(|| {
            catalog(DEFAULT_LOCALE).by_key.get(key)?.render(
                DEFAULT_LOCALE,
                variables,
                slots,
                counts,
                selections,
            )
        })
}

/// Resolves an interpolated catalog message, leaving variable values exactly as supplied.
pub fn format(key: &str, variables: &[(&str, &str)]) -> Option<String> {
    format_in(&selected_locale(), key, variables, &[])
}

/// Resolves a catalog message whose placeholders are positional, such as relative-time slots.
pub fn format_slots(key: &str, slots: &[&str]) -> Option<String> {
    format_in(&selected_locale(), key, &[], slots)
}

/// Resolves a catalog message with a plural count, selecting the locale's plural category.
pub fn format_count(
    key: &str,
    variable: &str,
    count: u64,
    variables: &[(&str, &str)],
) -> Option<String> {
    render_in(
        &selected_locale(),
        key,
        variables,
        &[],
        &[(variable, count)],
        &[],
    )
}

/// Resolves a catalog message with a select value, such as a change-request term.
pub fn format_select(
    key: &str,
    variable: &str,
    value: &str,
    variables: &[(&str, &str)],
) -> Option<String> {
    render_in(
        &selected_locale(),
        key,
        variables,
        &[],
        &[],
        &[(variable, value)],
    )
}

/// Resolves an explicit key, falling back to source-based lookup when the key is unavailable.
pub fn key_or_text(key: &str, source: &str) -> String {
    let locale = selected_locale();
    let resolved = key_in(&locale, key);
    if resolved.is_empty() {
        text_in(&locale, source)
    } else {
        resolved
    }
}

pub fn resolve_catalog_locale(language: Language, system_locales: &[String]) -> String {
    let supported = LANGUAGES.iter().map(|(code, _)| *code).collect::<Vec<_>>();
    if let Some(code) = language.wire()
        && code != "system"
        && let Some(locale) = supported.iter().find(|locale| **locale == code)
    {
        return (*locale).to_owned();
    }
    for tag in system_locales {
        if let Some(locale) = match_supported_locale(tag, &supported) {
            return locale;
        }
    }
    DEFAULT_LOCALE.to_owned()
}

fn match_supported_locale(tag: &str, supported: &[&str]) -> Option<String> {
    let normalized = tag.trim().to_lowercase().replace('_', "-");
    if normalized.is_empty() {
        return None;
    }
    let language = normalized.split('-').next().unwrap_or_default();
    let base = extension_base(&normalized);
    let exact = supported.iter().copied().find(|locale| {
        let candidate = locale.to_lowercase();
        candidate == normalized || candidate == base
    });
    if exact.is_some() || is_traditional_chinese(&normalized) {
        return exact.map(str::to_owned);
    }
    supported
        .iter()
        .copied()
        .find(|locale| locale.to_lowercase() == language)
        .map(str::to_owned)
}

/// The BCP 47 base before a single-character extension such as `-u-nu-latn`.
fn extension_base(normalized: &str) -> &str {
    let mut offset = 0;
    for segment in normalized.split('-') {
        if offset > 0 && segment.len() == 1 && segment.chars().all(|ch| ch.is_ascii_alphanumeric())
        {
            return &normalized[..offset - 1];
        }
        offset += segment.len() + 1;
    }
    normalized
}

fn is_traditional_chinese(normalized: &str) -> bool {
    ["zh-hant", "zh-tw", "zh-hk", "zh-mo"]
        .iter()
        .any(|prefix| normalized == *prefix || normalized.starts_with(&format!("{prefix}-")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_and_system_locales_follow_the_web_matcher() {
        for (region, locale, search) in [("pl-PL", "pl", "Szukaj"), ("sv-SE", "sv", "Sök")] {
            let active = resolve_catalog_locale(Language::System, &[region.to_owned()]);
            assert_eq!(active, locale);
            assert_eq!(key_in(&active, "37f93cf8a394f529"), search);
        }
        assert_eq!(
            resolve_catalog_locale(Language::Locale(1), &[]),
            "de".to_owned()
        );
        assert_eq!(
            resolve_catalog_locale(Language::System, &["fr-CA".to_owned()]),
            "fr".to_owned()
        );
        assert_eq!(
            resolve_catalog_locale(Language::Other, &["tlh".to_owned(), "pt_BR".to_owned()]),
            "pt-BR".to_owned()
        );
        assert_eq!(
            resolve_catalog_locale(
                Language::System,
                &["zh-Hant-TW".to_owned(), "de-DE".to_owned()]
            ),
            "de".to_owned()
        );
        assert_eq!(
            resolve_catalog_locale(Language::System, &["en-US-u-nu-latn".to_owned()]),
            "en".to_owned()
        );
    }

    #[test]
    fn catalog_uses_existing_translations_and_falls_back_to_english() {
        assert_eq!(text_in("de", "Settings"), "Einstellungen");
        assert_eq!(
            text_in("de", "A source string that is not in the catalog"),
            "A source string that is not in the catalog"
        );
        assert_eq!(key_in("de", "3289313a9cc92802"), "Fertig");
        assert_eq!(text_in("en", "Settings"), "Settings");
    }

    #[test]
    fn navigation_and_search_titles_resolve_for_every_settings_language() {
        let native: HashMap<&str, HashMap<&str, &str>> =
            serde_json::from_str(NATIVE_SETTINGS).unwrap();
        let mut unique = std::collections::HashSet::new();
        for item in crate::settings::searchable() {
            assert!(unique.insert((item.section, item.id)), "{}", item.id);
        }
        for &(locale, _) in CATALOGS {
            let _language = test_locale(locale);
            for (source, translations) in &native {
                if locale != DEFAULT_LOCALE {
                    let value = &translations[locale];
                    assert!(!value.trim().is_empty());
                    assert_eq!(settings_text(source), *value);
                    if let Some((_, tail)) = source.split_once('{') {
                        let (name, _) = tail.split_once('}').unwrap();
                        assert!(value.contains(&format!("{{{name}}}")), "{locale} {source}");
                    }
                }
            }
            let mut missing = Vec::new();
            let mut check = |source: &str, displayed: String| {
                if displayed.is_empty()
                    || (locale != DEFAULT_LOCALE
                        && displayed == source
                        && !catalog(locale).by_source.contains_key(source)
                        && !catalog(locale)
                            .by_key
                            .values()
                            .any(|v| v.as_simple() == Some(source)))
                {
                    missing.push(source.to_owned());
                }
            };
            for group in crate::settings::NAV_GROUPS {
                for section in group.sections {
                    check(section.label(), settings_text(section.label()));
                }
            }
            for item in crate::settings::searchable() {
                check(item.title, item.localized_title());
            }
            assert!(missing.is_empty(), "{locale} {missing:?}");
        }
    }

    #[test]
    fn ambiguous_sources_use_explicit_keys() {
        assert_eq!(text_in("de", "Stacked"), "Stacked");
        assert_eq!(key_in("de", "cc988b75573bfe24"), "Untereinander");
        let _locale = test_locale("de");
        assert_eq!(key_or_text("cc988b75573bfe24", "Stacked"), "Untereinander");
    }

    #[test]
    fn interpolated_messages_keep_argument_content() {
        assert_eq!(
            format_in("de", "5e26a7ec14a66804", &[("title", "Mein Projekt")], &[]).as_deref(),
            Some("Thread „Mein Projekt“ löschen?")
        );
        assert_eq!(
            format_in("de", "5792186af998d39a", &[], &["gestern", "heute"]).as_deref(),
            Some("Archiviert gestern · Erstellt heute")
        );
        assert_eq!(
            format_in("de", "497204e7b2dfae2d", &[("path", "/tmp/t3")], &[]).as_deref(),
            Some("Installiert unter /tmp/t3. Öffne ein neues Terminal, um es zu verwenden.")
        );
    }

    #[test]
    fn rich_messages_keep_nested_slots_and_dynamic_values() {
        assert_eq!(
            format_slots("862a3e2e99dfadb6", &["HUB"]).as_deref(),
            Some("Open simulators and emulators in the Device panel. Hub: HUB")
        );
        assert_eq!(
            format_slots("d714166664a03cf0", &["OpenAI", "", "my environment"]).as_deref(),
            Some(
                "Everyone using OpenAI for dictation or read aloud on my environment will lose access."
            )
        );
        assert_eq!(
            format_slots(
                "915b8067988c0cf0",
                &[
                    "",
                    "GH_TOKEN",
                    "",
                    "gh",
                    "GitHub",
                    "GitHub CLI",
                    "read and write access to pull requests and contents",
                ],
            )
            .as_deref(),
            Some(
                "A token saved here is used before GH_TOKEN and the gh login, so GitHub works without the GitHub CLI. Give it read and write access to pull requests and contents."
            )
        );
        assert_eq!(
            format_slots("b3951900097e0820", &["", "gh auth login"]).as_deref(),
            Some(
                "Sign in with gh auth login on the server host, then rescan to choose accounts here."
            )
        );
        assert_eq!(
            format_slots("420e82a6bb74e4f0", &["", "gh", "GitHub"]).as_deref(),
            Some("Choose which gh login each GitHub host uses, or turn a host off.")
        );
        assert_eq!(
            format_count("38eeb45ad3f80152", "count", 2, &[("account", "Ada")]).as_deref(),
            Some("Connected as Ada · 2 projects linked")
        );
    }

    #[test]
    fn plural_and_select_messages_use_the_active_catalog_forms() {
        for (number, category) in [
            (1, "one"),
            (2, "few"),
            (12, "many"),
            (21, "many"),
            (22, "few"),
        ] {
            assert_eq!(plural_category("pl", number), category);
        }
        let cpu_count =
            |locale| render_in(locale, "9086c514bf648d6b", &[], &[], &[("count", 0)], &[]);
        assert_eq!(cpu_count("fr").as_deref(), Some("0 processeur"));
        assert_eq!(cpu_count("fr-CA").as_deref(), Some("0 CPUs"));
        assert_eq!(
            render_in("de", "9d9449dceadb1b2c", &[], &[], &[("count", 1)], &[]).as_deref(),
            Some("1 weiteren anzeigen")
        );
        assert_eq!(
            render_in("de", "9d9449dceadb1b2c", &[], &[], &[("count", 3)], &[]).as_deref(),
            Some("3 weitere anzeigen")
        );
        assert_eq!(
            render_in("ru", "9d9449dceadb1b2c", &[], &[], &[("count", 2)], &[]).as_deref(),
            Some("Показать ещё 2")
        );
        assert_eq!(
            render_in("en", "e6283a02e2eee449", &[], &[], &[], &[("term", "mr")]).as_deref(),
            Some(
                "Detached HEAD: create and check out a branch to enable push and merge request actions."
            )
        );
        assert_eq!(
            render_in("de", "e6283a02e2eee449", &[], &[], &[], &[("term", "pr")]).as_deref(),
            Some(
                "Detached HEAD: Erstelle einen Branch und checke ihn aus, um Push- und Pull-Request-Aktionen zu aktivieren."
            )
        );
    }

    #[test]
    fn test_locale_is_scoped_to_the_current_thread() {
        assert_eq!(text("Settings"), "Settings");
        {
            let _locale = test_locale("de");
            assert_eq!(text("Settings"), "Einstellungen");
        }
        assert_eq!(text("Settings"), "Settings");
    }

    struct CatalogProbe;

    impl gpui::Render for CatalogProbe {
        fn render(
            &mut self,
            _: &mut gpui::Window,
            _: &mut gpui::Context<Self>,
        ) -> impl gpui::IntoElement {
            use gpui::{InteractiveElement as _, ParentElement as _, div};

            let plural = format_count("9d9449dceadb1b2c", "count", 3, &[]).unwrap_or_default();
            let select = format_select("e6283a02e2eee449", "term", "mr", &[]).unwrap_or_default();
            let plural_selector = format!("catalog-plural-{plural}");
            let select_selector = format!("catalog-select-{select}");
            div()
                .debug_selector(move || plural_selector.clone())
                .child(plural)
                .child(
                    div()
                        .debug_selector(move || select_selector.clone())
                        .child(select),
                )
        }
    }

    #[gpui::test]
    fn plural_and_select_follow_a_mounted_locale(cx: &mut gpui::TestAppContext) {
        let _english = test_locale("en");
        cx.update(gpui_component::init);
        let (probe, ref mut cx) = cx.add_window_view(|_, _| CatalogProbe);
        let draw = |cx: &mut gpui::VisualTestContext| {
            cx.update(|window, cx| {
                window.activate_window();
                window.draw(cx).clear(cx);
                window.run_next_frame_callbacks(cx);
            });
            cx.run_until_parked();
        };
        draw(cx);
        assert!(cx.debug_bounds("catalog-plural-Show 3 more").is_some());
        assert!(
            cx.debug_bounds(
                "catalog-select-Detached HEAD: create and check out a branch to enable push and merge request actions."
            )
            .is_some()
        );

        let _german = test_locale("de");
        cx.update(|_, cx| probe.update(cx, |_, cx| cx.notify()));
        draw(cx);
        assert!(
            cx.debug_bounds("catalog-plural-3 weitere anzeigen")
                .is_some()
        );
        assert!(
            cx.debug_bounds(
                "catalog-select-Detached HEAD: Erstelle einen Branch und checke ihn aus, um Push- und Merge-Request-Aktionen zu aktivieren."
            )
            .is_some()
        );
    }
}
