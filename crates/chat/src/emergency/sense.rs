//! How much a message reads like an emergency (PEN-747), for the wordings the patterns of
//! [`super`] miss and against the ones they take wrongly. Two linear models over hashed pieces of
//! the text: words, pairs of words, and runs of three to five letters. `train.rs` makes their
//! table, `sense.bin`, from made-up messages.

use super::Emergency;

/// Rows of the first model, which tells emergencies from the rest.
pub(super) const ROWS: usize = 1 << 17;
/// Rows of the second one, which tells the kinds apart.
pub(super) const KIND_ROWS: usize = 1 << 14;
pub(super) const KINDS: usize = Emergency::ALL.len();
/// Three `f32`: the size of a step of each model, and what the first adds.
const HEAD: usize = 12;
pub(super) const SIZE: usize = HEAD + ROWS + KIND_ROWS * KINDS;

const FEW: usize = 150;

/// Of a longer message, as many bytes at its start and at its end are looked at.
const HALF: usize = 3000;
/// How far ahead of the next kind the first must be to be told alone.
const UNSURE: f32 = 0.5;
/// Words between the two of a pair, plus one.
const PAIR: usize = 3;
/// A sentence is judged alone when it has as many words.
const SENTENCE: usize = 3;
/// What a part of a message must have over the whole.
const PART: f32 = 0.5;
/// A long run of words with no stop is also judged in windows of as many, by half of that.
const WINDOW: usize = 24;

/// The pieces of one text, and room for the next.
pub(super) struct Reader {
    plain: String,
    rows: Vec<u32>,
    seen: Vec<u64>,
}

impl Reader {
    pub(super) fn new() -> Self {
        Self {
            plain: String::new(),
            rows: Vec::new(),
            seen: vec![0; ROWS / 64],
        }
    }

    /// The row of each piece of `text`, once each.
    pub(super) fn rows(&mut self, text: &str) -> &[u32] {
        self.plain.clear();
        self.plain.push(' ');
        for word in words(text) {
            self.plain.push_str(word);
            self.plain.push(' ');
        }
        for row in self.rows.drain(..) {
            self.seen[row as usize / 64] = 0;
        }
        let Self { plain, rows, seen } = self;
        let mut add = |hash: u32| {
            let row = (hash ^ (hash >> 15)) % ROWS as u32;
            let (at, bit) = (row as usize / 64, 1_u64 << (row % 64));
            if seen[at] & bit == 0 {
                seen[at] |= bit;
                rows.push(row);
            }
        };
        let mut before = [0_u32; PAIR];
        for word in words(plain) {
            add(hash(0x811c_9dc5, word.as_bytes()));
            for first in before.iter().filter(|first| **first != 0) {
                add(hash(*first, word.as_bytes()));
            }
            before.rotate_right(1);
            before[0] = hash(0x1234_5671, word.as_bytes()) | 1;
        }
        for run in 3..=5 {
            for letters in plain.as_bytes().windows(run) {
                add(hash(0x5bd1_e995, letters));
            }
        }
        rows
    }
}

fn hash(seed: u32, bytes: &[u8]) -> u32 {
    bytes.iter().fold(seed, |hash, byte| {
        (hash ^ u32::from(*byte)).wrapping_mul(0x0100_0193)
    })
}

fn words(text: &str) -> impl Iterator<Item = &str> {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|word| !word.is_empty())
}

#[derive(Clone, Copy)]
pub(super) struct Kind {
    pub(super) first: Emergency,
    pub(super) next: Option<Emergency>,
}

/// What the sum of the weights is divided by. [`FEW`] keeps a text of two or three words, which
/// has few pieces, from a high score.
pub(super) fn size(rows: &[u32]) -> f32 {
    ((rows.len() + FEW) as f32).sqrt()
}

#[derive(Clone, Copy)]
pub(super) struct Table<'a>(pub(super) &'a [u8; SIZE]);

impl Table<'_> {
    fn head(self, at: usize) -> f32 {
        let mut bytes = [0; 4];
        bytes.copy_from_slice(&self.0[at * 4..at * 4 + 4]);
        f32::from_le_bytes(bytes)
    }

    /// Above 0, more likely an emergency than not.
    pub(super) fn score(self, rows: &[u32]) -> f32 {
        let weights = &self.0[HEAD..HEAD + ROWS];
        let sum: i32 = rows
            .iter()
            .map(|row| i32::from(weights[*row as usize].cast_signed()))
            .sum();
        sum as f32 * self.head(0) / size(rows) + self.head(2)
    }

    /// The likeliest kind, and the next one when it is nearly as likely.
    pub(super) fn kind(self, rows: &[u32]) -> Kind {
        let weights = &self.0[HEAD + ROWS..];
        let mut sums = [0_i32; KINDS];
        for row in rows {
            let at = *row as usize % KIND_ROWS * KINDS;
            for (sum, weight) in sums.iter_mut().zip(&weights[at..at + KINDS]) {
                *sum += i32::from(weight.cast_signed());
            }
        }
        let highest = |but| {
            (0..KINDS)
                .filter(|at| Some(*at) != but)
                .max_by_key(|at| sums[*at])
        };
        let first = highest(None).unwrap_or_default();
        let next = highest(Some(first)).unwrap_or_default();
        let ahead = (sums[first] - sums[next]) as f32 * self.head(1) / size(rows);
        Kind {
            first: Emergency::ALL[first],
            next: (ahead < UNSURE).then_some(Emergency::ALL[next]),
        }
    }

    /// The highest score of `text` and of its parts, and the kind of that one. `text` is
    /// lowercase without accents.
    pub(super) fn read(self, text: &str) -> (f32, Kind) {
        let ends = (text.len() > 2 * HALF).then(|| {
            let start = &text[..text.floor_char_boundary(HALF)];
            format!(
                "{start}\n{}",
                &text[text.ceil_char_boundary(text.len() - HALF)..]
            )
        });
        let text = ends.as_deref().unwrap_or(text);
        let mut reader = Reader::new();
        let rows = reader.rows(text);
        let mut best = (self.score(rows), self.kind(rows));
        let whole = text.trim().len();
        let mut part = |part: &str| {
            if part.trim().len() < whole && words(part).nth(SENTENCE - 1).is_some() {
                let rows = reader.rows(part);
                let score = self.score(rows) - PART;
                if score > best.0 {
                    best = (score, self.kind(rows));
                }
            }
        };
        let mut last = "";
        for sentence in text.split(['.', '!', '?', ';', '\n']) {
            part(sentence);
            if !last.trim().is_empty() {
                let from = last.as_ptr() as usize - text.as_ptr() as usize;
                let to = sentence.as_ptr() as usize - text.as_ptr() as usize + sentence.len();
                part(&text[from..to]);
            }
            if !sentence.trim().is_empty() {
                last = sentence;
            }
            windows(sentence, &mut part);
        }
        best
    }
}

fn windows<'a>(sentence: &'a str, part: &mut impl FnMut(&'a str)) {
    let mut start = 0;
    let mut half = 0;
    let mut count = 0;
    for word in words(sentence) {
        let at = word.as_ptr() as usize - sentence.as_ptr() as usize;
        count += 1;
        if count == WINDOW / 2 {
            half = at;
        }
        if count == WINDOW {
            part(&sentence[start..at + word.len()]);
            start = half;
            half = at;
            count = WINDOW / 2;
        }
    }
    if start > 0 {
        part(&sentence[start..]);
    }
}

static TABLE: &[u8; SIZE] = include_bytes!("sense.bin");

/// How much `text` reads like an emergency, and of which kind.
pub(super) fn read(text: &str) -> (f32, Kind) {
    Table(TABLE).read(text)
}

#[cfg(test)]
#[path = "train.rs"]
mod train;
