//! Which word of a sound is heard when, as its environment reports it.
use serde_json::Value;
use std::ops::Range;

pub(super) struct Word {
    /// UTF-16 units of the text that the sound was made from.
    pub units: Range<usize>,
    pub from: f64,
    pub to: f64,
}

#[derive(Default)]
pub(super) struct Timing {
    pub words: Vec<Word>,
    levels: Vec<(f64, f32)>,
    pub estimated: bool,
}

impl Timing {
    /// How many words and levels are known, which is where the next answer goes on.
    pub fn after(&self) -> (usize, usize) {
        (self.words.len(), self.levels.len())
    }

    /// Takes an answer of the environment, and tells whether it was the last one.
    pub fn learn(&mut self, answer: &Value, text: &str) -> bool {
        for word in answer["words"].as_array().into_iter().flatten() {
            let unit = |key: &str| word[key].as_u64().unwrap_or(0) as usize;
            self.words.push(Word {
                units: unit("start")..unit("end"),
                from: word["startSeconds"].as_f64().unwrap_or(0.),
                to: word["endSeconds"].as_f64().unwrap_or(0.),
            });
        }
        for level in answer["levels"].as_array().into_iter().flatten() {
            let of = |key: &str| level[key].as_f64().unwrap_or(0.);
            self.levels.push((of("seconds"), of("level") as f32));
        }
        let done = answer["done"] != false;
        if let Some(length) = answer["durationSeconds"].as_f64()
            && done
            && self.words.is_empty()
        {
            self.words = estimate(text, length);
            self.estimated = true;
        }
        done
    }

    /// The word heard at a time, a moment early so the highlight does not trail the voice.
    pub fn word_at(&self, seconds: f64) -> Option<&Word> {
        let next = self
            .words
            .partition_point(|word| word.from <= seconds + 0.06);
        self.words.get(next.checked_sub(1)?)
    }

    /// When a unit of the text is heard. Speech is not sought by an estimate, which is off by words.
    pub fn seconds_at(&self, unit: usize) -> Option<f64> {
        let word = self.words.iter().find(|word| word.units.end > unit)?;
        (!self.estimated && word.to >= word.from).then_some(word.from)
    }

    /// How loud the sound is at a time, silent where it was not measured yet.
    pub fn level_at(&self, seconds: f64) -> f32 {
        let next = self.levels.partition_point(|(at, _)| *at <= seconds);
        let level = |index: usize| self.levels.get(index).copied();
        let before = next.checked_sub(1).and_then(level);
        match (before, level(next)) {
            (Some((from, low)), Some((to, high))) => {
                if seconds - from <= to - seconds {
                    low
                } else {
                    high
                }
            }
            (None, Some((_, high))) => high,
            (Some((from, low)), None) => {
                let spacing = next
                    .checked_sub(2)
                    .and_then(level)
                    .map_or(0., |(at, _)| from - at);
                if seconds - from > spacing { 0. } else { low }
            }
            (None, None) => 0.,
        }
    }
}

/// Spreads the words over the sound by how long they take to say.
fn estimate(text: &str, length: f64) -> Vec<Word> {
    let mut words = Vec::new();
    let mut weights = 0.;
    let mut unit = 0;
    for part in text.split_inclusive(char::is_whitespace) {
        let word = part.trim_end();
        let size = word.encode_utf16().count();
        if size > 0 {
            let pause = match word.chars().last() {
                Some('.' | '!' | '?' | '。' | '！' | '？') => 4,
                Some(',' | ';' | ':' | '，' | '、' | '；' | '：') => 2,
                _ => 0,
            };
            let from = weights;
            weights += (size + 1 + pause) as f64;
            words.push(Word {
                units: unit..unit + size,
                from,
                to: weights,
            });
        }
        unit += part.encode_utf16().count();
    }
    for word in &mut words {
        word.from *= length / weights;
        word.to *= length / weights;
    }
    words
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn reported_words_can_be_sought_and_estimated_ones_only_followed() {
        let mut told = Timing::default();
        assert!(!told.learn(
            &json!({"done":false,"words":[
                {"start":0,"end":2,"startSeconds":0.0,"endSeconds":0.4},
                {"start":3,"end":8,"startSeconds":0.5,"endSeconds":1.0},
            ],"levels":[{"seconds":0.0,"level":0.2},{"seconds":0.1,"level":0.8}]}),
            "Hi there",
        ));
        assert_eq!(told.after(), (2, 2));
        assert_eq!(told.word_at(0.45).map(|w| w.units.clone()), Some(3..8));
        assert_eq!(told.seconds_at(4), Some(0.5));
        assert_eq!((told.level_at(0.08), told.level_at(0.5)), (0.8, 0.));

        let mut guessed = Timing::default();
        assert!(guessed.learn(
            &json!({"done":true,"words":[],"durationSeconds":2.0}),
            "🙂 a. b"
        ));
        let units: Vec<_> = guessed.words.iter().map(|w| w.units.clone()).collect();
        assert_eq!(units, [0..2, 3..5, 6..7]);
        assert_eq!(guessed.words.last().map(|w| w.to), Some(2.));
        assert_eq!(guessed.seconds_at(3), None);
    }
}
