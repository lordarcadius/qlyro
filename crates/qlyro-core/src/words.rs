use std::collections::HashSet;

/// Words are taken from this much of an item, so that a huge log cannot flood the word list.
const WORD_SOURCE_BYTES: usize = 32 * 1024;
const WORD_CHARS: std::ops::RangeInclusive<usize> = 3..=32;
const MAX_NEAR_WORDS: usize = 32;

/// The words in the history, held in memory to find the ones near a mistyped word.
#[derive(Default)]
pub(crate) struct Words {
    pub last_id: i64,
    list: Vec<Word>,
}

struct Word {
    letters: u32,
    chars: u8,
    text: Box<str>,
}

impl Words {
    pub fn count(&self) -> usize {
        self.list.len()
    }

    pub fn add(&mut self, id: i64, text: String) {
        self.last_id = id;
        self.list.push(Word {
            letters: letters(&text),
            chars: text.chars().count() as u8,
            text: text.into(),
        });
    }

    /// Finds words near a mistyped one:
    /// - nothing for a short word, or one that is in the history as typed
    /// - with `unfinished`, a word also matches when only its start does
    pub fn near(&self, word: &str, unfinished: bool) -> Vec<&str> {
        let wanted: Vec<char> = word.chars().collect();
        let allowed = match wanted.len() {
            0..=3 => return Vec::new(),
            4..=7 => 1,
            _ => 2,
        };
        let mask = letters(word);
        let known = self.list.iter().any(|candidate| {
            mask & !candidate.letters == 0
                && (*candidate.text == *word || unfinished && candidate.text.starts_with(word))
        });
        if known {
            return Vec::new();
        }
        let mut found: Vec<(usize, usize, &str)> = Vec::new();
        for candidate in &self.list {
            let length = candidate.chars as usize;
            if length + allowed < wanted.len()
                || (mask & !candidate.letters).count_ones() as usize > allowed
                || (!unfinished
                    && (length > wanted.len() + allowed
                        || (candidate.letters & !mask).count_ones() as usize > allowed))
            {
                continue;
            }
            let distance = distance(&wanted, &candidate.text, unfinished);
            if distance <= allowed {
                found.push((distance, length.abs_diff(wanted.len()), &candidate.text));
            }
        }
        found.sort_unstable();
        let nearest = found.first().map_or(0, |f| f.0);
        found
            .into_iter()
            .take_while(|f| f.0 == nearest)
            .take(MAX_NEAR_WORDS)
            .map(|f| f.2)
            .collect()
    }
}

/// Splits text into lower-case words. Vowel signs of Indian scripts count as part of a word.
pub(crate) fn split(text: &str) -> impl Iterator<Item = String> {
    text.split(|c: char| {
        !(c.is_alphanumeric() || c == '_' || ('\u{0900}'..='\u{0DFF}').contains(&c))
    })
    .filter(|word| !word.is_empty())
    .map(str::to_lowercase)
}

pub(crate) fn distinct(text: &str) -> HashSet<String> {
    let mut end = text.len().min(WORD_SOURCE_BYTES);
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    split(&text[..end])
        .filter(|word| WORD_CHARS.contains(&word.chars().count()))
        .collect()
}

fn letters(word: &str) -> u32 {
    word.chars().fold(0, |mask, c| mask | 1 << (c as u32 % 32))
}

/// Counts wrong, missing, extra and swapped letters. `prefix` allows any ending in `candidate`.
fn distance(wanted: &[char], candidate: &str, prefix: bool) -> usize {
    let candidate: Vec<char> = candidate.chars().collect();
    let width = candidate.len() + 1;
    let mut before = vec![0; width];
    let mut last: Vec<usize> = (0..width).collect();
    let mut row = vec![0; width];
    for (i, a) in wanted.iter().enumerate() {
        row[0] = i + 1;
        for (j, b) in candidate.iter().enumerate() {
            let mut best = (last[j] + usize::from(a != b))
                .min(last[j + 1] + 1)
                .min(row[j] + 1);
            if i > 0 && j > 0 && *a == candidate[j - 1] && wanted[i - 1] == *b {
                best = best.min(before[j - 1] + 1);
            }
            row[j + 1] = best;
        }
        std::mem::swap(&mut before, &mut last);
        std::mem::swap(&mut last, &mut row);
    }
    if prefix {
        *last.iter().min().unwrap()
    } else {
        last[width - 1]
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn near(list: &[&str], word: &str, unfinished: bool) -> Vec<String> {
        let mut words = Words::default();
        for (id, text) in list.iter().enumerate() {
            words.add(id as i64, text.to_string());
        }
        let found = words.near(word, unfinished);
        found.into_iter().map(String::from).collect()
    }

    #[test]
    fn counts_each_kind_of_mistake_once() {
        let d = |a: &str, b: &str| distance(&a.chars().collect::<Vec<_>>(), b, false);
        assert_eq!(d("manager", "manager"), 0);
        assert_eq!(d("manger", "manager"), 1);
        assert_eq!(d("mannager", "manager"), 1);
        assert_eq!(d("manaher", "manager"), 1);
        assert_eq!(d("mangaer", "manager"), 1);
        assert_eq!(d("clipbaord", "keyboard"), 5);
    }

    #[test]
    fn longer_words_allow_more_mistakes() {
        let list = ["note", "clipboard"];
        assert_eq!(near(&list, "nota", false), ["note"]);
        assert!(near(&list, "nxta", false).is_empty());
        assert_eq!(near(&list, "clpibaord", false), ["clipboard"]);
        assert!(near(&list, "not", false).is_empty());
    }

    #[test]
    fn an_unfinished_word_matches_the_start() {
        assert_eq!(near(&["clipboard"], "clibp", true), ["clipboard"]);
        assert!(near(&["clipboard"], "clibp", false).is_empty());
    }

    #[test]
    fn keeps_only_the_nearest_words() {
        let list = ["receive", "received", "deceived"];
        assert_eq!(near(&list, "recieved", false), ["received"]);
    }

    #[test]
    fn a_word_in_the_history_needs_no_correction() {
        let list = ["form", "from", "information"];
        assert!(near(&list, "form", false).is_empty());
        assert!(near(&list, "infor", true).is_empty());
        assert_eq!(near(&["from", "information"], "form", false), ["from"]);
    }

    #[test]
    fn splits_words_in_any_script() {
        let words: Vec<_> = split("Hello, नमस्ते world_1!").collect();
        assert_eq!(words, ["hello", "नमस्ते", "world_1"]);
    }
}
