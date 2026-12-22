//! The snooze menu, resolved as in `threadSettled.ts`: soonest first, one row per wake minute.
use crate::usage_data::{Zone, iso_from_ms};
use serde_json::Value;

const MINUTE_MS: i64 = 60_000;
const DAY_MS: i64 = 86_400_000;
const INDEFINITE: &str = "9999-12-31T23:59:59.000Z";

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Day {
    Today,
    Tomorrow,
    /// Days after Sunday.
    Week(i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Preset {
    After(i64),
    At { day: Day, minute: i64 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Label {
    Text(&'static str),
    Count(&'static str, i64),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Choice {
    preset: Option<Preset>,
    pub label: Label,
    /// The wake day, when the label leaves it out.
    pub day: Option<&'static str>,
    pub wake_ms: Option<i64>,
}

pub fn presets(settings: &Value) -> Vec<Preset> {
    let Some(rows) = settings["snoozePresets"].as_array() else {
        let at = |day, hour: i64| Preset::At {
            day,
            minute: hour * 60,
        };
        return vec![
            Preset::After(60),
            Preset::After(180),
            at(Day::Today, 18),
            at(Day::Tomorrow, 9),
            at(Day::Week(1), 9),
        ];
    };
    rows.iter().filter_map(preset).collect()
}

fn preset(row: &Value) -> Option<Preset> {
    match row["kind"].as_str()? {
        "after" => row["minutes"]
            .as_i64()
            .filter(|n| *n > 0)
            .map(Preset::After),
        "at" => {
            let day = match row["day"].as_str()? {
                "today" => Day::Today,
                "tomorrow" => Day::Tomorrow,
                "sunday" => Day::Week(0),
                "monday" => Day::Week(1),
                "tuesday" => Day::Week(2),
                "wednesday" => Day::Week(3),
                "thursday" => Day::Week(4),
                "friday" => Day::Week(5),
                "saturday" => Day::Week(6),
                _ => return None,
            };
            let (hour, minute) = row["time"].as_str()?.split_once(':')?;
            Some(Preset::At {
                day,
                minute: hour.parse::<i64>().ok()? * 60 + minute.parse::<i64>().ok()?,
            })
        }
        _ => None,
    }
}

fn weekday(day: i64) -> &'static str {
    match day {
        0 => "Sunday",
        1 => "Monday",
        2 => "Tuesday",
        3 => "Wednesday",
        4 => "Thursday",
        5 => "Friday",
        _ => "Saturday",
    }
}

fn next_weekday(day: i64) -> &'static str {
    match day {
        0 => "Next Sunday",
        1 => "Next Monday",
        2 => "Next Tuesday",
        3 => "Next Wednesday",
        4 => "Next Thursday",
        5 => "Next Friday",
        _ => "Next Saturday",
    }
}

fn date(ms: i64, zone: &Zone) -> String {
    zone.local_input_value(ms)[..10].to_owned()
}

/// The local calendar day as days since the epoch.
fn local_day(ms: i64, zone: &Zone) -> Option<i64> {
    let midnight = Zone::Utc.parse_local(&format!("{}T00:00", date(ms, zone)), None)?;
    Some(midnight / DAY_MS)
}

fn resolve(preset: Preset, now: i64, zone: &Zone) -> Option<Choice> {
    let today = local_day(now, zone)?;
    let of_week = |day: i64| (day + 4).rem_euclid(7);
    match preset {
        Preset::After(minutes) => {
            let wake = now + minutes * MINUTE_MS;
            let day = local_day(wake, zone)?;
            Some(Choice {
                preset: Some(preset),
                label: if minutes % 1_440 == 0 {
                    Label::Count("In {count} days", minutes / 1_440)
                } else if minutes % 60 == 0 {
                    Label::Count("In {count} hours", minutes / 60)
                } else {
                    Label::Count("In {count} minutes", minutes)
                },
                day: (day != today).then(|| weekday(of_week(day))),
                wake_ms: Some(wake),
            })
        }
        Preset::At { day, minute } => {
            let ahead = match day {
                Day::Today => 0,
                Day::Tomorrow => 1,
                Day::Week(day) => match (day - of_week(today)).rem_euclid(7) {
                    0 => 7,
                    n => n,
                },
            };
            let date = date((today + ahead) * DAY_MS, &Zone::Utc);
            // A time the clocks skip moves an hour later, as a JavaScript date does.
            let wake = [minute, minute + 60].into_iter().find_map(|m| {
                zone.parse_local(&format!("{date}T{:02}:{:02}", m / 60, m % 60), None)
            })?;
            if wake <= now {
                return None;
            }
            let mut wake_day = None;
            let label = match (ahead, day) {
                (0, _) if minute < 12 * 60 => "This morning",
                (0, _) if minute < 17 * 60 => "This afternoon",
                (0, _) => "This evening",
                (1, _) => "Tomorrow",
                (_, Day::Week(1)) => {
                    wake_day = Some("Monday");
                    "Next week"
                }
                (7, Day::Week(day)) => next_weekday(day),
                (_, Day::Week(day)) => weekday(day),
                _ => return None,
            };
            Some(Choice {
                preset: Some(preset),
                label: Label::Text(label),
                day: wake_day,
                wake_ms: Some(wake),
            })
        }
    }
}

pub fn menu(presets: &[Preset], now: i64, zone: &Zone) -> Vec<Choice> {
    let mut choices: Vec<_> = presets
        .iter()
        .filter_map(|preset| resolve(*preset, now, zone))
        .collect();
    let minute = |choice: &Choice| choice.wake_ms.map(|ms| ms.div_euclid(MINUTE_MS));
    choices.sort_by_key(minute);
    choices.dedup_by_key(|choice| minute(choice));
    choices.push(Choice {
        preset: None,
        label: Label::Text("Indefinitely"),
        day: None,
        wake_ms: None,
    });
    choices
}

impl Choice {
    /// The wake time to send. A duration starts at selection; a set time that passed is gone.
    pub fn until(&self, now: i64) -> Option<String> {
        match (self.preset, self.wake_ms) {
            (Some(Preset::After(minutes)), _) => Some(iso_from_ms(now + minutes * MINUTE_MS)),
            (_, Some(wake)) => (wake > now).then(|| iso_from_ms(wake)),
            (_, None) => Some(INDEFINITE.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::usage::parse_timestamp;
    use serde_json::json;

    fn at(text: &str) -> i64 {
        parse_timestamp(text).unwrap()
    }

    #[test]
    fn choices_follow_the_wake_day_and_drop_repeated_or_past_times() {
        let labels = |now: &str, settings: Value| -> Vec<_> {
            menu(&presets(&settings), at(now), &Zone::Utc)
                .into_iter()
                .map(|c| (c.label, c.day, c.wake_ms.map(iso_from_ms)))
                .collect()
        };
        let iso = |s: &str| Some(format!("{s}:00.000Z"));
        // Sunday: Monday 09:00 and tomorrow 09:00 are the same row, and 18:00 has passed.
        assert_eq!(
            labels("2026-12-20T22:30:00Z", json!({})),
            [
                (
                    Label::Count("In {count} hours", 1),
                    None,
                    iso("2026-12-20T23:30")
                ),
                (
                    Label::Count("In {count} hours", 3),
                    Some("Monday"),
                    iso("2026-12-21T01:30")
                ),
                (Label::Text("Tomorrow"), None, iso("2026-12-21T09:00")),
                (Label::Text("Indefinitely"), None, None),
            ]
        );
        let rows = json!({"snoozePresets":[
            {"kind":"at","day":"monday","time":"09:00"},
            {"kind":"at","day":"tuesday","time":"09:00"},
            {"kind":"at","day":"friday","time":"08:15"},
            {"kind":"after","minutes":90},
            {"kind":"at","day":"today","time":"13:00"}
        ]});
        assert_eq!(
            labels("2026-12-22T10:00:00Z", rows),
            [
                (
                    Label::Count("In {count} minutes", 90),
                    None,
                    iso("2026-12-22T11:30")
                ),
                (Label::Text("This afternoon"), None, iso("2026-12-22T13:00")),
                (Label::Text("Friday"), None, iso("2026-12-25T08:15")),
                (
                    Label::Text("Next week"),
                    Some("Monday"),
                    iso("2026-12-28T09:00")
                ),
                (Label::Text("Next Tuesday"), None, iso("2026-12-29T09:00")),
                (Label::Text("Indefinitely"), None, None),
            ]
        );
    }

    #[test]
    fn a_set_time_keeps_its_wall_clock_across_a_clock_change() {
        let zone = Zone::Local("America/New_York".into());
        let settings = json!({"snoozePresets":[{"kind":"at","day":"tomorrow","time":"09:00"},
            {"kind":"at","day":"tomorrow","time":"02:30"}]});
        let menu = menu(&presets(&settings), at("2026-03-07T17:00:00Z"), &zone);
        let wakes: Vec<_> = menu.iter().map(|c| c.wake_ms.map(iso_from_ms)).collect();
        assert_eq!(wakes[0].as_deref(), Some("2026-03-08T07:30:00.000Z"));
        assert_eq!(wakes[1].as_deref(), Some("2026-03-08T13:00:00.000Z"));
    }

    #[test]
    fn durations_start_at_selection_and_passed_times_expire() {
        let now = at("2026-12-22T17:59:00Z");
        let menu = menu(&presets(&json!({})), now, &Zone::Utc);
        let later = now + 2 * MINUTE_MS;
        assert_eq!(menu[0].label, Label::Text("This evening"));
        assert_eq!(menu[0].until(later), None);
        assert_eq!(
            menu[1].until(later).as_deref(),
            Some("2026-12-22T19:01:00.000Z")
        );
        assert_eq!(
            menu.last().unwrap().until(later).as_deref(),
            Some(INDEFINITE)
        );
    }
}
