//! Learns from examples whether a label belongs to a document: a weight for each word that speaks for or against it (logistic
//! regression), or which of several labels does (complement naive Bayes), and how sure it has to be so that it is mostly right.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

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
const WORDS: usize = 60;
/// What is less off than that may well be chance.
const CHANCE: f32 = 8.0;
const ROUNDS: usize = 10;
/// So many right ones make up for a wrong one: a tag beside others does little harm, ...
pub const TAG: f32 = 1.0;
/// ... a document has one type only, ...
const ONE: f32 = 1.5;
/// ... and a word that decides that alone has to be a clear case.
const CLEAR: f32 = 4.0;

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
fn some<T: Copy>(l: Vec<T>, n: usize) -> Vec<T> {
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
/// label; `None` if nobody has said yet. `words` is how many words there are, and `harm` how much a wrong one counts.
pub fn learn(
    id: i64,
    docs: &[Features],
    words: usize,
    harm: f32,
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
    // each of those looked at stands for so many of them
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
        enough(tried, stands * harm)?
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

/// How sure it has to be, from what those held back came to: where the right ones are the most ahead of the wrong ones.
fn enough(mut tried: Vec<(f32, bool)>, harm: f32) -> Option<f32> {
    tried.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut right, mut wrong, mut best, mut most) = (0f32, 0f32, None, 0f32);
    for (i, (score, y)) in tried.iter().enumerate() {
        if *y {
            right += 1.0;
        } else {
            wrong += harm;
        }
        let next = tried.get(i + 1).map_or(score - 1.0, |n| n.0);
        if right - wrong > most && right >= 3.0 && next < *score {
            most = right - wrong;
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

/// What is known of labels of which a document has one, such as its type (complement naive Bayes). Good with few examples, and
/// learned by counting once.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct OneOf {
    /// `None` is one that is not given by itself, but a document may well be of that kind.
    labels: Vec<Option<i64>>,
    /// What speaks for each before a word is read.
    start: Vec<f32>,
    /// In the order of their numbers: for which labels a word speaks, by their place, and how much.
    words: Vec<(u32, Vec<(u16, f32)>)>,
    /// By how much the best has to be ahead of the next.
    sure: f32,
}

/// Counts for words that were never seen with a label.
const UNSEEN: f32 = 0.3;
/// Most documents tried out.
const LEFT_OUT: usize = 3000;
/// Most words kept for each label.
const EACH: usize = 3000;

/// How much a word speaks for a label that has `own` of `all` there is of it.
fn speaks(all: f32, own: f32) -> f32 {
    ((all + UNSEEN) / (all - own + UNSEEN)).ln()
}

/// The best label and by how much it is ahead.
fn ahead(scores: &[f32]) -> (usize, f32) {
    let (mut best, mut next) = ((0, f32::MIN), f32::MIN);
    for (i, s) in scores.iter().enumerate() {
        if *s > best.1 {
            next = best.1;
            best = (i, *s);
        } else if *s > next {
            next = *s;
        }
    }
    (best.0, best.1 - next)
}

/// Learns about labels of one kind. `of` says which one a document has; `None` if nobody has said yet. Only those in `give`,
/// which is in order, are given to documents.
fn learn_one_of(
    docs: &[Features],
    words: usize,
    give: &[i64],
    of: impl Fn(usize) -> Option<i64>,
) -> Option<OneOf> {
    let filed: Vec<(usize, i64)> = (0..docs.len()).filter_map(|i| Some((i, of(i)?))).collect();
    let mut count: BTreeMap<i64, u32> = BTreeMap::new();
    for (_, l) in &filed {
        *count.entry(*l).or_default() += 1;
    }
    // one example may be anything; together those are "something else"
    let labels: Vec<i64> = (count.iter())
        .filter(|(_, n)| **n >= 2)
        .map(|(l, _)| *l)
        .take(u16::MAX as usize)
        .collect();
    let given: Vec<Option<i64>> = (labels.iter())
        .map(|l| give.binary_search(l).is_ok().then_some(*l))
        .collect();
    if count.len() < 2 || given.iter().all(Option::is_none) {
        return None;
    }
    let place = |l: i64| labels.binary_search(&l).ok();
    let mut by_word: Vec<Vec<(u16, f32)>> = vec![vec![]; words];
    let mut all = vec![0f32; words];
    let mut there = vec![0u32; words];
    let mut total = vec![0f32; labels.len()];
    let mut order: Vec<(Option<usize>, usize)> =
        filed.iter().map(|(i, l)| (place(*l), *i)).collect();
    order.sort_unstable();
    for (c, i) in &order {
        for (w, v) in &docs[*i] {
            all[*w as usize] += v;
            there[*w as usize] += 1;
            let Some(c) = *c else { continue };
            total[c] += v;
            match by_word[*w as usize].last_mut() {
                Some((last, sum)) if *last as usize == c => *sum += v,
                _ => by_word[*w as usize].push((c as u16, *v)),
            }
        }
    }
    let sum: f32 = all.iter().sum();
    let used = all.iter().filter(|a| **a > 0.0).count() as f32;
    let long = sum / filed.len() as f32;
    let start = |total: f32| (((sum - total) / sum) + UNSEEN * used / sum).ln() * long;
    let starts: Vec<f32> = total.iter().map(|t| start(*t)).collect();
    // each document as if it was not there: what would the others say about it?
    let mut tried: Vec<(f32, bool)> = some(order, LEFT_OUT)
        .into_iter()
        .filter_map(|(own, i)| {
            let mut scores = starts.clone();
            for (w, v) in &docs[i] {
                let w = *w as usize;
                // without this document it would be in one only, and not known
                if there[w] <= 2 {
                    continue;
                }
                for (c, n) in &by_word[w] {
                    let n = if own == Some(*c as usize) { n - v } else { *n };
                    scores[*c as usize] += v * speaks(all[w] - v, n);
                }
            }
            let (best, by) = ahead(&scores);
            given[best]?;
            Some((by, own == Some(best)))
        })
        .collect();
    tried.sort_by(|a, b| b.0.total_cmp(&a.0));
    // one that fits may be chance
    let (mut worth, mut most, mut sure) = (0f32, 1f32, None);
    for (i, (by, right)) in tried.iter().enumerate() {
        worth += if *right { 1.0 } else { -ONE };
        let next = tried.get(i + 1).map_or(0.0, |n| n.0);
        if worth > most && next < *by {
            most = worth;
            sure = Some((by + next) / 2.0);
        }
    }
    let sure = sure?;
    // of many words those that say most
    let mut each: Vec<Vec<(f32, u32)>> = vec![vec![]; labels.len()];
    for (w, l) in by_word.iter().enumerate() {
        for (c, n) in l {
            each[*c as usize].push((speaks(all[w], *n) * n, w as u32));
        }
    }
    let mut kept: BTreeMap<u32, Vec<(u16, f32)>> = BTreeMap::new();
    for l in &mut each {
        l.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1.cmp(&b.1)));
        l.truncate(EACH);
    }
    for (c, l) in each.iter().enumerate() {
        for (_, w) in l {
            let n = by_word[*w as usize]
                .iter()
                .find(|(o, _)| *o as usize == c)
                .map_or(0.0, |(_, n)| *n);
            // two digits are enough, and are stored in less space
            let says = (speaks(all[*w as usize], n) * 100.0).round() / 100.0;
            kept.entry(*w).or_default().push((c as u16, says));
        }
    }
    Some(OneOf {
        labels: given,
        start: starts,
        words: kept.into_iter().collect(),
        sure,
    })
}

impl OneOf {
    /// Which words it needs.
    pub fn words(&self) -> impl Iterator<Item = u32> {
        self.words.iter().map(|(w, _)| *w)
    }
    /// See `Label::renumber`.
    pub fn renumber(&mut self, kept: &[u32]) {
        for (w, _) in &mut self.words {
            *w = kept.partition_point(|k| k < w) as u32;
        }
    }
    /// The label that fits, if one is clearly ahead.
    pub fn fits(&self, x: &Features) -> Option<i64> {
        let mut scores = self.start.clone();
        for (w, v) in x {
            if let Ok(i) = self.words.binary_search_by_key(w, |(w, _)| *w) {
                for (c, says) in &self.words[i].1 {
                    scores[*c as usize] += v * says;
                }
            }
        }
        if scores.is_empty() {
            return None;
        }
        let (best, by) = ahead(&scores);
        (by >= self.sure).then_some(self.labels[best])?
    }
}

/// Labels of which a document has one: its type, or its storage path.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Kind {
    /// Those a few words give away, such as "Rechnung".
    clear: Vec<Label>,
    /// For the others all words count together.
    all: OneOf,
}

impl Kind {
    /// See `learn_one_of`.
    pub fn learn(
        docs: &[Features],
        words: usize,
        give: &[i64],
        of: impl Fn(usize) -> Option<i64>,
    ) -> Self {
        Self {
            clear: (give.iter())
                .filter_map(|id| learn(*id, docs, words, CLEAR, |i| Some(of(i)? == *id)))
                .collect(),
            all: learn_one_of(docs, words, give, of).unwrap_or_default(),
        }
    }
    pub fn words(&self) -> impl Iterator<Item = u32> {
        (self.clear.iter().flat_map(Label::words)).chain(self.all.words())
    }
    /// See `Label::renumber`.
    pub fn renumber(&mut self, kept: &[u32]) {
        self.clear.iter_mut().for_each(|l| l.renumber(kept));
        self.all.renumber(kept);
    }
    /// The labels that fit, the best first.
    pub fn fits(&self, x: &Features) -> Vec<i64> {
        let mut l = fitting(&self.clear, x);
        l.extend(self.all.fits(x).filter(|id| !l.contains(id)));
        l
    }
}

/// Which of these labels fit, the best first.
pub fn fitting(labels: &[Label], x: &Features) -> Vec<i64> {
    let mut l: Vec<(i64, f32)> = (labels.iter())
        .filter_map(|l| Some((l.id, l.fits(x)?)))
        .collect();
    l.sort_by(|a, b| b.1.total_cmp(&a.1));
    l.into_iter().map(|(id, _)| id).collect()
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
        let l = learn(5, &docs, 10, TAG, |i| Some(i % 3 == 0)).unwrap();
        assert!(l.fits(&vec![(0, 0.7), (4, 0.7)]).is_some());
        assert!(l.fits(&vec![(4, 0.7)]).is_none());
        // a dozen documents are enough if it is that clear, and half a dozen
        for few in [12, 7] {
            let l = learn(5, &docs[..few], 10, TAG, |i| Some(i % 3 == 0)).unwrap();
            assert!(l.fits(&vec![(0, 0.7), (4, 0.7)]).is_some(), "{few}");
            assert!(l.fits(&vec![(4, 0.7)]).is_none(), "{few}");
        }
        // given as the dice fell: better not at all than wrong
        assert!(learn(5, &docs, 10, TAG, |i| Some(mixed(i * 7).is_multiple_of(11))).is_none());
        assert!(
            learn(5, &docs, 10, TAG, |i| Some(i < 2)).is_none(),
            "two are too few"
        );
        assert!(
            learn(5, &docs, 10, TAG, |i| (i % 3 == 0).then_some(true)).is_none(),
            "nothing to tell it from"
        );
    }

    #[test]
    fn tells_which_of_several_it_is() {
        // words 0 to 2 say which, 3 and up nothing; the third is not given by itself, and some were not filed
        let docs: Vec<Features> = (0..60)
            .map(|i| vec![(i % 3, 0.5), (3 + mixed(i as usize) as u32 % 5, 0.5)])
            .collect();
        let of = |i: usize| (!i.is_multiple_of(7)).then_some([10, 20, 30][i % 3]);
        for few in [20, 60] {
            let l = learn_one_of(&docs[..few], 8, &[10, 20], of).unwrap();
            assert_eq!(l.fits(&vec![(0, 0.5), (4, 0.5)]), Some(10), "{few}");
            assert_eq!(l.fits(&vec![(1, 0.5), (4, 0.5)]), Some(20), "{few}");
            assert_eq!(l.fits(&vec![(2, 0.5), (4, 0.5)]), None, "not to be given");
        }
        // one label only, or given as the dice fell
        assert!(learn_one_of(&docs, 8, &[10], |_| Some(10)).is_none());
        let dice = learn_one_of(&docs, 8, &[0, 1, 2, 3], |i| Some(mixed(i * 7) as i64 & 3));
        let given = |l: OneOf| docs.iter().filter(|d| l.fits(d).is_some()).count();
        assert!(dice.map_or(0, given) < 6);
    }
}
