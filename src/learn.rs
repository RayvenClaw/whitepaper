//! Learns from examples whether a label belongs to a document: a weight for each word that speaks for or against it (logistic
//! regression), and how sure it has to be so that it is mostly right.
use serde::{Deserialize, Serialize};

/// The words of a document by their number, and how much each stands out in it.
pub type Features = Vec<(u32, f32)>;

/// What is known of one label.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Label {
    pub id: i64,
    bias: f32,
    /// By number, those that say most.
    words: Vec<(u32, f32)>,
    /// What a document must come to.
    sure: f32,
}

/// Fewer examples teach nothing.
const EXAMPLES: usize = 3;
/// So many can be tried out: some are held back, and it is seen whether they are recognised.
const TRIED: usize = 6;
/// Most documents looked at for one label: so many with it, and three times as many without. More hardly make it better.
const MOST: usize = 1000;
/// Most words kept for one label.
const WORDS: usize = 150;
/// What is less off than that may well be chance.
const CHANCE: f32 = 8.0;
/// Of the documents that get a label by themselves so many have to be right.
const RIGHT: f32 = 0.85;
const ROUNDS: usize = 10;

struct Fit {
    weights: Vec<f32>,
    /// How much each weight was changed already: words that are often there learn slower.
    moved: Vec<f32>,
    /// How much more often each word is in documents with the label than in others, or 0 for those that say little.
    tells: Vec<f32>,
    bias: f32,
}

impl Fit {
    fn new(words: usize) -> Self {
        Self {
            weights: vec![0.0; words],
            moved: vec![0.0; words],
            tells: vec![0.0; words],
            bias: 0.0,
        }
    }
    fn score(&self, x: &Features) -> f32 {
        let sum: f32 = x.iter().map(|(w, v)| self.weights[*w as usize] * v).sum();
        self.bias + sum
    }
    /// `all` are the documents, and whether each has the label.
    fn learn(&mut self, all: &[(&Features, bool)]) {
        let with = all.iter().filter(|(_, y)| *y).count() as f32;
        let without = all.len() as f32 - with;
        self.choose(all, with, without);
        let all: Vec<(Features, bool)> = (all.iter())
            .map(|(x, y)| {
                let x = x.iter().filter_map(|(w, v)| {
                    let t = self.tells[*w as usize];
                    (t != 0.0).then_some((*w, v * t))
                });
                (x.collect(), *y)
            })
            .collect();
        // a rare label is not to be drowned out by all that do not have it
        let rare = (without / with.max(1.0)).sqrt().clamp(1.0, 4.0);
        self.bias = ((with * rare) / without.max(1.0)).ln();
        let mut bias_moved = 1.0;
        for _ in 0..ROUNDS {
            for (x, y) in &all {
                let p = 1.0 / (1.0 + (-self.score(x)).exp());
                let off = if *y { (1.0 - p) * rare } else { -p };
                if off.abs() < 0.01 {
                    continue;
                }
                for (w, v) in x.iter() {
                    let (w, step) = (*w as usize, off * v);
                    self.moved[w] += step * step;
                    self.weights[w] += 0.5 * step / (self.moved[w].sqrt() + 1e-6);
                }
                bias_moved += off * off;
                self.bias += 0.1 * off / f32::sqrt(bias_moved);
            }
        }
        for (w, t) in self.weights.iter_mut().zip(&self.tells) {
            *w *= t;
        }
    }
}

impl Fit {
    /// Finds the words that say most. With all of them, a few examples would teach what was there by chance.
    fn choose(&mut self, all: &[(&Features, bool)], with: f32, without: f32) {
        let (a, b) = (&mut self.weights, &mut self.moved);
        a.fill(0.0);
        b.fill(0.0);
        for (x, y) in all {
            for (w, _) in x.iter() {
                let l = if *y { &mut *a } else { &mut *b };
                l[*w as usize] += 1.0;
            }
        }
        let n = with + without;
        // it cannot be more than the number of documents
        let chance = CHANCE.min(n / 2.0);
        let mut most: Vec<(f32, u32, f32)> = vec![];
        for (w, (a, b)) in a.iter().zip(b.iter()).enumerate() {
            let there = a + b;
            if there < 2.0 {
                continue;
            }
            // by how much it is off from what chance would do (chi-squared)
            let off = a * (without - b) - b * (with - a);
            let sum = n * off * off / (with * without * there * (n - there).max(0.5));
            if sum > chance {
                let (p, q) = ((a + 0.5) / (with + 1.0), (b + 0.5) / (without + 1.0));
                most.push((sum, w as u32, (p / q).ln()));
            }
        }
        most.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        most.truncate(WORDS);
        self.weights.fill(0.0);
        self.moved.fill(0.0);
        self.tells.fill(0.0);
        for (_, w, t) in most {
            self.tells[w as usize] = t.abs();
        }
    }
}

/// `n` of them, spread evenly.
fn some(l: Vec<usize>, n: usize) -> Vec<usize> {
    if l.len() <= n {
        return l;
    }
    (0..n).map(|i| l[i * l.len() / n]).collect()
}

/// Mixes the numbers in the same way each time, so that the same documents teach the same.
fn mixed(i: usize) -> u64 {
    (i as u64 + 1)
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .rotate_left(31)
        .wrapping_mul(0xBF58_476D_1CE4_E5B9)
}

/// What the documents teach about a label, or `None` if it cannot be told from them. `has` says for each whether it has the
/// label; `None` if nobody has said yet. `words` is how many words there are.
pub fn learn(
    id: i64,
    docs: &[Features],
    words: usize,
    has: impl Fn(usize) -> Option<bool>,
) -> Option<Label> {
    let (mut with, mut without) = (vec![], vec![]);
    for i in 0..docs.len() {
        match has(i) {
            Some(true) => with.push(i),
            Some(false) => without.push(i),
            None => {}
        }
    }
    if with.len() < EXAMPLES || without.len() < EXAMPLES {
        return None;
    }
    let there = without.len();
    let (with, without) = (some(with, MOST), some(without, 3 * MOST));
    // each of those looked at stands for so many
    let stands = there as f32 / without.len() as f32;
    // the parts are held back by turns, and each has its share of both
    let mut all: Vec<(usize, bool, usize)> = vec![];
    for (l, y) in [(&with, true), (&without, false)] {
        all.extend(l.iter().enumerate().map(|(k, i)| (*i, y, k % 3)));
    }
    all.sort_by_key(|(i, _, _)| mixed(*i));
    let mut fit = Fit::new(words);
    let sure = if with.len() >= TRIED {
        let mut tried: Vec<(f32, bool)> = vec![];
        for part in 0..3 {
            let of = |held: bool| {
                all.iter()
                    .filter(move |(_, _, p)| (*p == part) == held)
                    .map(|(i, y, _)| (&docs[*i], *y))
            };
            fit.learn(&of(false).collect::<Vec<_>>());
            tried.extend(of(true).map(|(x, y)| (fit.score(x), y)));
        }
        enough(tried, stands)?
    } else {
        // too few to try it: only what is quite clear
        0.8
    };
    fit.learn(
        &all.iter()
            .map(|(i, y, _)| (&docs[*i], *y))
            .collect::<Vec<_>>(),
    );
    let mut kept: Vec<(u32, f32)> = (0u32..)
        .zip(fit.weights)
        .filter(|(_, w)| w.abs() > 0.01)
        .collect();
    kept.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
    kept.truncate(WORDS);
    kept.sort_unstable_by_key(|(w, _)| *w);
    Some(Label {
        id,
        bias: fit.bias,
        words: kept,
        sure,
    })
}

/// How sure it has to be to be right often enough, from what those held back came to.
fn enough(mut tried: Vec<(f32, bool)>, stands: f32) -> Option<f32> {
    tried.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut right, mut wrong, mut best) = (0f32, 0f32, None);
    for (i, (score, y)) in tried.iter().enumerate() {
        if *y {
            right += 1.0;
        } else {
            wrong += stands;
        }
        let next = tried.get(i + 1).map_or(score - 1.0, |n| n.0);
        if right >= 3.0 && right / (right + wrong) >= RIGHT && next < *score {
            best = Some((score + next) / 2.0);
        }
    }
    // below that it is more likely not to belong there
    best.map(|b| b.max(0.0))
}

impl Label {
    /// Which words it needs.
    pub fn words(&self) -> impl Iterator<Item = u32> {
        self.words.iter().map(|(w, _)| *w)
    }
    /// From now on the number of a word is its place in `kept`, which is in order and has all it needs.
    pub fn renumber(&mut self, kept: &[u32]) {
        for (w, _) in &mut self.words {
            *w = kept.partition_point(|k| k < w) as u32;
        }
    }
    /// By how much a document is above what is needed. `x` is in the order of the numbers.
    pub fn fits(&self, x: &Features) -> Option<f32> {
        let mut sum = self.bias;
        for (w, v) in x {
            if let Ok(i) = self.words.binary_search_by_key(w, |(w, _)| *w) {
                sum += self.words[i].1 * v;
            }
        }
        Some(sum - self.sure).filter(|m| *m > 0.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn learns_what_can_be_learned() {
        // word 0 says it, words 1 to 9 say nothing
        let docs: Vec<Features> = (0..90)
            .map(|i| {
                let noise = 1 + mixed(i) as u32 % 9;
                let mut l = vec![(noise, 0.7)];
                if i % 3 == 0 {
                    l.insert(0, (0, 0.7));
                }
                l
            })
            .collect();
        let l = learn(5, &docs, 10, |i| Some(i % 3 == 0)).unwrap();
        assert!(l.fits(&vec![(0, 0.7), (4, 0.7)]).is_some());
        assert!(l.fits(&vec![(4, 0.7)]).is_none());
        // a dozen documents are enough if it is that clear, and half a dozen
        for few in [12, 7] {
            let l = learn(5, &docs[..few], 10, |i| Some(i % 3 == 0)).unwrap();
            assert!(l.fits(&vec![(0, 0.7), (4, 0.7)]).is_some(), "{few}");
            assert!(l.fits(&vec![(4, 0.7)]).is_none(), "{few}");
        }
        // given as the dice fell: better not at all than wrong
        assert!(learn(5, &docs, 10, |i| Some(mixed(i * 7).is_multiple_of(11))).is_none());
        assert!(
            learn(5, &docs, 10, |i| Some(i < 2)).is_none(),
            "two are too few"
        );
        assert!(
            learn(5, &docs, 10, |i| (i % 3 == 0).then_some(true)).is_none(),
            "nothing to tell it from"
        );
    }
}
