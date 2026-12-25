//! Makes `sense.bin`: `cargo test -p moltis-chat --lib make_the_table -- --ignored`. The messages
//! are all made up. The same lists and [`SEED`] give the same table.

use {
    super::*,
    crate::emergency::{apart, fold, tests::kind},
};

const SEED: u64 = 747;
const ROUNDS: usize = 40;
const RATE: f32 = 0.1;
const SHRINK: f32 = 5e-4;

/// Kept apart, the lists that `emergency_tests` measures on are not here.
const URGENT: [&str; 2] = [
    include_str!("../emergency_tests/urgent.txt"),
    include_str!("../emergency_tests/more_urgent.txt"),
];
const CALM: [&str; 2] = [
    include_str!("../emergency_tests/calm.txt"),
    include_str!("../emergency_tests/more_calm.txt"),
];

struct Example {
    rows: Vec<u32>,
    kind: Option<usize>,
}

struct Dice(u64);

impl Dice {
    fn shuffle(&mut self, order: &mut [usize]) {
        for at in (1..order.len()).rev() {
            self.0 ^= self.0 << 13;
            self.0 ^= self.0 >> 7;
            self.0 ^= self.0 << 17;
            order.swap(at, (self.0 % (at as u64 + 1)) as usize);
        }
    }
}

/// Weights that move less the more they have moved.
struct Weights {
    values: Vec<f32>,
    moved: Vec<f32>,
}

impl Weights {
    fn new(size: usize) -> Self {
        Self {
            values: vec![0.0; size],
            moved: vec![1e-8; size],
        }
    }

    fn pull(&mut self, at: usize, slope: f32) {
        let slope = slope + SHRINK * self.values[at];
        self.moved[at] += slope * slope;
        self.values[at] -= RATE * slope / self.moved[at].sqrt();
    }

    /// One byte a weight, and what a step is worth.
    fn small(&self) -> (f32, impl Iterator<Item = u8>) {
        let step = self
            .values
            .iter()
            .fold(0.0_f32, |max, value| max.max(value.abs()))
            / 127.0;
        let bytes = self
            .values
            .iter()
            .map(move |value| ((value / step).round() as i8).cast_unsigned());
        (step, bytes)
    }
}

fn table(examples: &[Example]) -> Vec<u8> {
    let size = |example: &Example| 1.0 / size(&example.rows);
    let mut dice = Dice(SEED);
    let mut order: Vec<usize> = (0..examples.len()).collect();
    let mut urgent = Weights::new(ROWS);
    let mut base = 0.0_f32;
    for _ in 0..ROUNDS {
        dice.shuffle(&mut order);
        for example in order.iter().map(|at| &examples[*at]) {
            let size = size(example);
            let sum: f32 = example
                .rows
                .iter()
                .map(|row| urgent.values[*row as usize])
                .sum();
            let truth = f32::from(u8::from(example.kind.is_some()));
            let off = 1.0 / (1.0 + (-(sum * size + base)).exp()) - truth;
            for row in &example.rows {
                urgent.pull(*row as usize, off * size);
            }
            base -= 0.02 * off;
        }
    }
    let mut order: Vec<usize> = (0..examples.len())
        .filter(|at| examples[*at].kind.is_some())
        .collect();
    let mut kinds = Weights::new(KIND_ROWS * KINDS);
    for _ in 0..ROUNDS {
        dice.shuffle(&mut order);
        for example in order.iter().map(|at| &examples[*at]) {
            let size = size(example);
            let at = |row: &u32| *row as usize % KIND_ROWS * KINDS;
            let mut odds = [0.0_f32; KINDS];
            for row in &example.rows {
                for (odd, value) in odds.iter_mut().zip(&kinds.values[at(row)..]) {
                    *odd += value * size;
                }
            }
            let top = odds.iter().copied().fold(f32::MIN, f32::max);
            let all: f32 = odds.iter().map(|odd| (odd - top).exp()).sum();
            for (kind, odd) in odds.iter().enumerate() {
                let truth = f32::from(u8::from(example.kind == Some(kind)));
                let off = (odd - top).exp() / all - truth;
                for row in &example.rows {
                    kinds.pull(at(row) + kind, off * size);
                }
            }
        }
    }
    let (urgent_step, urgent) = urgent.small();
    let (kind_step, kinds) = kinds.small();
    let head = [urgent_step, kind_step, base];
    head.into_iter()
        .flat_map(f32::to_le_bytes)
        .chain(urgent)
        .chain(kinds)
        .collect()
}

#[test]
#[ignore = "writes sense.bin"]
fn make_the_table() -> std::io::Result<()> {
    let mut reader = Reader::new();
    let mut example = |message: &str, kind| Example {
        rows: reader.rows(&apart(&fold(message))).to_vec(),
        kind,
    };
    let mut examples = Vec::new();
    for (letter, message) in URGENT
        .iter()
        .flat_map(|list| list.lines())
        .filter_map(|line| line.split_once('|'))
    {
        let kind = kind(letter);
        examples.push(example(
            message,
            Emergency::ALL.iter().position(|other| *other == kind),
        ));
    }
    examples.extend(
        CALM.iter()
            .flat_map(|list| list.lines())
            .map(|message| example(message, None)),
    );
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/src/emergency/sense.bin");
    std::fs::write(path, table(&examples))
}
