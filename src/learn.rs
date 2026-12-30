//! Learns from examples which labels belong to a document. It looks at words, and at pieces of them, four letters each:
//! those are the same in "Rechnung" and "Stromrechnung", and most of them are left where the text recognition misread a
//! letter. For each label a line is drawn between the documents that have it and those that do not (a linear support
//! vector machine), and documents that were held back say how far beyond it one has to be.
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// The pieces in a text by their number, in order, and how much each stands out in it.
pub type Features = Vec<(u32, f32)>;

/// Pieces go by a number of so many bits. Two may have the same; that is rare, and does little harm.
const BITS: u32 = 20;
const PIECE: usize = 4;
/// So many words at the beginning are looked at once more, on their own: that is where a letter says what it is.
const BEGINNING: usize = 30;
/// How much they count beside the whole text, ...
const FIRST: f32 = 0.5;
/// ... and who it is from.
const FROM: f32 = 0.1;

/// Beside the pieces of the text (0), of its beginning (1) and the sender (2).
const WHOLE: u32 = 4;

/// Number of a piece of the text, or of its beginning, or of a sender.
fn number(piece: &[char], of: u32) -> u32 {
    let mut h = 0x811c_9dc5 ^ of;
    for c in piece {
        h = (h ^ *c as u32).wrapping_mul(0x0100_0193);
    }
    h = (h ^ (h >> 15)).wrapping_mul(0x85eb_ca6b);
    (h ^ (h >> 13)) >> (32 - BITS)
}

/// The pieces of the first `words` words. A long text does not count more than a short one.
fn pieces(text: &str, words: usize, of: u32) -> Features {
    let mut all: Vec<u32> = vec![];
    let mut word: Vec<char> = vec![];
    let split = text.split(|c: char| !c.is_alphanumeric());
    for w in split.filter(|w| !w.is_empty()).take(words) {
        // the whole word, too: a rare one says more than its pieces
        word.clear();
        word.extend(w.chars().flat_map(char::to_lowercase));
        if word.len() >= 3 {
            all.push(number(&word, of | WHOLE));
        }
        word.insert(0, ' ');
        // which digits there are says nothing, but how many
        for c in word.iter_mut().filter(|c| c.is_ascii_digit()) {
            *c = '0';
        }
        word.push(' ');
        if word.len() <= PIECE {
            all.push(number(&word, of));
        } else {
            all.extend(word.windows(PIECE).map(|p| number(p, of)));
        }
    }
    all.sort_unstable();
    let mut out: Features = vec![];
    for i in all {
        match out.last_mut() {
            Some((last, n)) if *last == i => *n += 1.0,
            _ => out.push((i, 1.0)),
        }
    }
    let mut sum = 0.0;
    for (_, n) in &mut out {
        *n = 1.0 + n.ln();
        sum += *n * *n;
    }
    for (_, n) in &mut out {
        *n /= f32::sqrt(sum);
    }
    out
}

/// What is looked at in a document. `from` is its correspondent.
pub fn read(text: &str, from: Option<i64>) -> Features {
    let mut x = pieces(text, usize::MAX, 0);
    x.extend((pieces(text, BEGINNING, 1).into_iter()).map(|(i, v)| (i, v * FIRST)));
    x.extend(from.map(|id| (number(&id.to_string().chars().collect::<Vec<_>>(), 2), FROM)));
    x.sort_unstable_by_key(|(i, _)| *i);
    x.dedup_by(|b, a| {
        let same = a.0 == b.0;
        a.1 += if same { b.1 } else { 0.0 };
        same
    });
    x
}

/// The pieces that are known, and how much each counts: a rare one says more.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Known {
    numbers: Vec<u32>,
    rare: Vec<f32>,
}

impl Known {
    /// Learns that from `docs`, which are then as `place` makes them.
    pub fn learn(docs: &mut [Features]) -> Self {
        let mut there = vec![0u32; 1 << BITS];
        for (i, _) in docs.iter().flatten() {
            there[*i as usize] += 1;
        }
        let n = docs.len() as f32;
        // what is in one document only says nothing about others
        let (numbers, rare) = (0u32..)
            .zip(there)
            .filter(|(_, d)| *d >= 2)
            .map(|(i, d)| (i, ((n + 1.0) / (d as f32 + 1.0)).ln() + 1.0))
            .unzip();
        let known = Self { numbers, rare };
        for d in docs {
            *d = known.place(d);
        }
        known
    }
    /// From here on a piece goes by its place among those that are known.
    pub fn place(&self, x: &Features) -> Features {
        x.iter()
            .filter_map(|(i, v)| {
                let at = self.numbers.binary_search(i).ok()?;
                Some((at as u32, v * self.rare[at]))
            })
            .collect()
    }
    /// Forgets all pieces but these places, which are in order.
    pub fn keep(&mut self, places: &[u32]) {
        self.numbers = places.iter().map(|p| self.numbers[*p as usize]).collect();
        self.rare = places.iter().map(|p| self.rare[*p as usize]).collect();
    }
    pub fn len(&self) -> usize {
        self.numbers.len()
    }
}

/// What is known of one label.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Label {
    /// `None` is one that is not given by itself, but a document may well be of that kind.
    pub id: Option<i64>,
    bias: f32,
    /// By place, those that say most.
    pieces: Vec<(u32, f32)>,
    /// What a document must come to, if this is a label of which it can have several.
    sure: f32,
}

/// Fewer examples of a tag teach nothing.
const EXAMPLES: usize = 3;
/// Most pieces kept for a type or storage path, and for a tag.
const ONE: usize = 5000;
const TAG: usize = 2000;
/// So many right types make up for a wrong one. A wrong tag beside others does less harm, and counts once.
const HARM: f32 = 1.5;

/// The line between the documents with a label and the others.
#[derive(Clone)]
struct Line {
    weights: Vec<f32>,
    bias: f32,
}

impl Line {
    fn score(&self, x: &Features) -> f32 {
        let sum: f32 = x.iter().map(|(i, v)| self.weights[*i as usize] * v).sum();
        self.bias + sum
    }
    fn push(&mut self, x: &Features, tells: &[f32], by: f32) {
        for (i, v) in x {
            self.weights[*i as usize] += by * v * tells[*i as usize];
        }
        self.bias += by;
    }
    /// What says most, with three digits: more would only take up space.
    fn most(&self, n: usize) -> Vec<(u32, f32)> {
        let mut l: Vec<(u32, f32)> = (0u32..)
            .zip(self.weights.iter().map(|w| (w * 1000.0).round() / 1000.0))
            .filter(|(_, w)| *w != 0.0)
            .collect();
        l.sort_unstable_by(|a, b| b.1.abs().total_cmp(&a.1.abs()).then(a.0.cmp(&b.0)));
        l.truncate(n);
        l.sort_unstable_by_key(|(i, _)| *i);
        l
    }
}

/// Mixes the numbers in the same way each time, so that the same documents teach the same.
fn mixed(i: usize, round: usize) -> u64 {
    ((i as u64 + 1) ^ ((round as u64) << 32))
        .wrapping_mul(0x9E37_79B9_7F4A_7C15)
        .rotate_left(31)
        .wrapping_mul(0xBF58_476D_1CE4_E5B9)
}

/// A document with its place among the parts that are held back by turns.
struct Example<'a> {
    x: &'a Features,
    has: bool,
    part: usize,
}

/// Those near the line decide where it is, and by how much each: dual coordinate descent, as in LIBLINEAR.
struct Fit<'a> {
    all: &'a [Example<'a>],
    /// How much a document counts that has the label, and one that has not: a rare label is not to be drowned out.
    counts: [f32; 2],
    /// How much each piece counts, squared: more if it is much more often with the label, or without.
    tells: Vec<f32>,
    /// The length of each document, squared, with that.
    long: Vec<f32>,
}

impl<'a> Fit<'a> {
    fn new(all: &'a [Example<'a>], counts: [f32; 2], size: usize) -> Self {
        Self {
            all,
            counts,
            tells: vec![0.0; size],
            long: vec![0.0; all.len()],
        }
    }

    /// Finds out what tells the documents with the label from the others, without those held back.
    fn compare(&mut self, held: usize) {
        let mut there = vec![[0f32; 2]; self.tells.len()];
        let mut n = [0f32; 2];
        for e in self.all.iter().filter(|e| e.part != held) {
            n[usize::from(!e.has)] += 1.0;
            for (i, _) in e.x {
                there[*i as usize][usize::from(!e.has)] += 1.0;
            }
        }
        for (t, [with, without]) in self.tells.iter_mut().zip(there) {
            let often = (with + 1.0) / (n[0] + 2.0);
            let otherwise = (without + 1.0) / (n[1] + 2.0);
            *t = ((often / otherwise).ln().abs() + 0.5).powi(2);
        }
        for (l, e) in self.long.iter_mut().zip(self.all) {
            *l =
                e.x.iter()
                    .map(|(i, v)| v * v * self.tells[*i as usize])
                    .sum();
        }
        // so that they are about as long whatever the label
        let usual = self.long.iter().sum::<f32>() / self.long.len() as f32;
        let scale = 1.0 / usual.max(f32::MIN_POSITIVE);
        self.tells.iter_mut().for_each(|t| *t *= scale);
        self.long.iter_mut().for_each(|l| *l *= scale);
    }

    /// Goes over these documents once and leaves those that may still matter. Returns how far off it was at most.
    fn round(&self, line: &mut Line, pull: &mut [f32], docs: &mut Vec<usize>, n: usize) -> f32 {
        docs.sort_unstable_by_key(|i| mixed(*i, n));
        let mut most = 0f32;
        docs.retain(|&i| {
            let e = &self.all[i];
            let side = if e.has { 1.0 } else { -1.0 };
            let give = 0.5 / self.counts[usize::from(!e.has)];
            let off = side * line.score(e.x) - 1.0 + give * pull[i];
            if pull[i] == 0.0 && off > 0.0 {
                return off < 0.3;
            }
            let new = (pull[i] - off / (self.long[i] + 1.0 + give)).max(0.0);
            most = most.max(off.abs());
            if new != pull[i] {
                line.push(e.x, &self.tells, (new - pull[i]) * side);
            }
            pull[i] = new;
            true
        });
        most
    }

    /// The line, and what each document comes to if it is not learned from.
    fn learn(&mut self, parts: usize) -> (Line, Vec<f32>) {
        let nothing = Line {
            weights: vec![0.0; self.tells.len()],
            bias: 0.0,
        };
        let mut line = nothing.clone();
        let mut pull = vec![0f32; self.all.len()];
        let mut near = vec![];
        self.compare(usize::MAX);
        for n in 0..24 {
            // most are far from it, and are looked at only now and then
            let whole = n % 4 == 0;
            if whole {
                near = (0..self.all.len()).collect();
            }
            if self.round(&mut line, &mut pull, &mut near, n) < 0.1 && whole {
                break;
            }
        }
        // without some of them the line moves only a little: those far from it do not matter then, either
        let near: Vec<usize> = (0..self.all.len())
            .filter(|i| {
                let e = &self.all[*i];
                pull[*i] > 0.0 || line.score(e.x) * if e.has { 1.0 } else { -1.0 } < 1.5
            })
            .collect();
        let mut held = vec![0f32; self.all.len()];
        for part in 0..parts {
            self.compare(part);
            let (mut line, mut pull) = (nothing.clone(), pull.clone());
            let mut near = near.clone();
            near.retain(|i| self.all[*i].part != part);
            for i in &near {
                let side = if self.all[*i].has { 1.0 } else { -1.0 };
                line.push(self.all[*i].x, &self.tells, pull[*i] * side);
            }
            for n in 0..6 {
                self.round(&mut line, &mut pull, &mut near, n);
            }
            for (e, h) in self.all.iter().zip(&mut held) {
                if e.part == part {
                    *h = line.score(e.x);
                }
            }
        }
        (line, held)
    }
}

/// With few documents each part held back is a small one, so that enough is left to learn from.
fn parts(docs: usize) -> usize {
    if docs < 500 { 8 } else { 4 }
}

/// Learns about one label. For each document, whether it has it.
fn separate(docs: &[(&Features, bool)], size: usize) -> (Line, Vec<f32>) {
    let parts = parts(docs.len());
    // each part has its share of both
    let mut seen = [0usize; 2];
    let all: Vec<Example> = docs
        .iter()
        .map(|(x, has)| {
            let n = &mut seen[usize::from(!has)];
            *n += 1;
            Example {
                x,
                has: *has,
                part: *n % parts,
            }
        })
        .collect();
    let counts = seen.map(|n| docs.len() as f32 / (2.0 * n.max(1) as f32));
    Fit::new(&all, counts, size).learn(parts)
}

/// Where to stop, so that the right ones are the most ahead of the wrong ones: `tried` says what each came to, and if it
/// was right.
fn enough(mut tried: Vec<(f32, bool)>, harm: f32, least: f32) -> Option<f32> {
    tried.sort_by(|a, b| b.0.total_cmp(&a.0));
    let (mut worth, mut most, mut best) = (0f32, least, None);
    for (i, (score, right)) in tried.iter().enumerate() {
        worth += if *right { 1.0 } else { -harm };
        let next = tried.get(i + 1).map_or(score - 1.0, |n| n.0);
        if worth > most && next < *score {
            most = worth;
            best = Some((score + next) / 2.0);
        }
    }
    best
}

impl Label {
    /// What the documents teach about a tag, or `None` if it cannot be told from them. `has` says which have it, and `size`
    /// how many pieces are known.
    pub fn learn(
        id: i64,
        docs: &[Features],
        size: usize,
        has: impl Fn(usize) -> bool,
    ) -> Option<Self> {
        let docs: Vec<(&Features, bool)> = (docs.iter().enumerate())
            .map(|(i, x)| (x, has(i)))
            .collect();
        let with = docs.iter().filter(|d| d.1).count();
        if with < EXAMPLES || docs.len() - with < EXAMPLES {
            return None;
        }
        let (line, held) = separate(&docs, size);
        let tried = held.into_iter().zip(docs.iter().map(|d| d.1)).collect();
        Some(Self {
            id: Some(id),
            bias: line.bias,
            pieces: line.most(TAG),
            // one that fits may be chance; and nearer to the others it is more likely not to belong there
            sure: enough(tried, 1.0, 1.0)?.max(-0.6),
        })
    }
    fn score(&self, x: &Features) -> f32 {
        let mut own = self.pieces.iter().peekable();
        let mut sum = self.bias;
        for (i, v) in x {
            while own.next_if(|(o, _)| o < i).is_some() {}
            if let Some((_, w)) = own.next_if(|(o, _)| o == i) {
                sum += w * v;
            }
        }
        sum
    }
    /// Which pieces it needs.
    pub fn pieces(&self) -> impl Iterator<Item = u32> {
        self.pieces.iter().map(|(i, _)| *i)
    }
    /// From now on the place of a piece is that in `kept`, which is in order and has all it needs.
    pub fn renumber(&mut self, kept: &[u32]) {
        for (i, _) in &mut self.pieces {
            *i = kept.partition_point(|k| k < i) as u32;
        }
    }
}

/// Which of these tags fit, the best first.
pub fn fitting(labels: &[Label], x: &Features) -> Vec<i64> {
    let mut l: Vec<(i64, f32)> = (labels.iter())
        .filter_map(|l| Some((l.id?, l.score(x) - l.sure)))
        .filter(|(_, by)| *by >= 0.0)
        .collect();
    l.sort_by(|a, b| b.1.total_cmp(&a.1));
    l.into_iter().map(|(id, _)| id).collect()
}

/// Labels of which a document has one: its type, or its storage path.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Kind {
    pub labels: Vec<Label>,
    /// By how much the best has to be ahead of the next. `None` if that never was enough.
    sure: Option<f32>,
}

/// The best and by how much it is ahead.
fn ahead(scores: impl Iterator<Item = f32>) -> (usize, f32) {
    let (mut best, mut next) = ((0, f32::MIN), f32::MIN);
    for (i, s) in scores.enumerate() {
        if s > best.1 {
            next = best.1;
            best = (i, s);
        } else if s > next {
            next = s;
        }
    }
    (best.0, best.1 - next)
}

impl Kind {
    /// `of` says which one a document has; `None` if nobody has said yet. Only those in `give`, which is in order, are given.
    pub fn learn(
        docs: &[Features],
        size: usize,
        give: &[i64],
        of: impl Fn(usize) -> Option<i64>,
    ) -> Self {
        let filed: Vec<(&Features, i64)> = (docs.iter().enumerate())
            .filter_map(|(i, x)| Some((x, of(i)?)))
            .collect();
        let mut count: BTreeMap<i64, usize> = BTreeMap::new();
        for (_, l) in &filed {
            *count.entry(*l).or_default() += 1;
        }
        // one example may be anything; it is still something else than the others
        let known: Vec<i64> = (count.iter())
            .filter(|(_, n)| **n >= 2)
            .map(|(l, _)| *l)
            .collect();
        let given = |l: &i64| give.binary_search(l).is_ok();
        if known.len() < 2 || !known.iter().any(given) {
            return Self::default();
        }
        let mut labels = vec![];
        let mut held: Vec<Vec<f32>> = vec![vec![]; filed.len()];
        for l in &known {
            let docs: Vec<(&Features, bool)> = filed.iter().map(|(x, of)| (*x, of == l)).collect();
            let (line, scores) = separate(&docs, size);
            for (h, s) in held.iter_mut().zip(scores) {
                h.push(s);
            }
            labels.push(Label {
                id: given(l).then_some(*l),
                bias: line.bias,
                pieces: line.most(ONE),
                sure: 0.0,
            });
        }
        let tried = held.into_iter().zip(&filed).filter_map(|(h, (_, of))| {
            let (best, by) = ahead(h.into_iter());
            labels[best].id.map(|id| (by, id == *of))
        });
        let sure = enough(tried.collect(), HARM, 1.0);
        Self { labels, sure }
    }

    /// The one that fits, if it is clearly ahead.
    pub fn fits(&self, x: &Features) -> Option<i64> {
        let (best, by) = ahead(self.labels.iter().map(|l| l.score(x)));
        self.labels
            .get(best)?
            .id
            .filter(|_| self.sure.is_some_and(|s| by >= s))
    }

    /// The most likely ones, the best first, however sure.
    pub fn likely(&self, x: &Features, n: usize) -> Vec<i64> {
        let mut l: Vec<(f32, Option<i64>)> =
            self.labels.iter().map(|l| (l.score(x), l.id)).collect();
        l.sort_by(|a, b| b.0.total_cmp(&a.0));
        l.into_iter().filter_map(|(_, id)| id).take(n).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn learned(texts: &[String]) -> (Known, Vec<Features>) {
        let mut docs: Vec<Features> = texts.iter().map(|t| read(t, None)).collect();
        (Known::learn(&mut docs), docs)
    }

    #[test]
    fn a_tag_is_learned_if_it_can_be() {
        let texts: Vec<String> = (0..90)
            .map(|i| {
                let what = if i % 3 == 0 {
                    "Stromrechnung"
                } else {
                    "Mitteilung"
                };
                format!("{what} von heute, Zeichen {}", mixed(i, 1) % 9000)
            })
            .collect();
        let (known, docs) = learned(&texts);
        let fits = |l: &Label, t: &str| {
            !fitting(std::slice::from_ref(l), &known.place(&read(t, None))).is_empty()
        };
        for few in [90, 12, 10] {
            let l = Label::learn(5, &docs[..few], known.len(), |i| i % 3 == 0).unwrap();
            // also as a part of another word, and misread
            for t in ["Stromrechnung", "Gasrechnung von heute", "Stronrechnunq"] {
                assert!(fits(&l, t), "{few}: {t}");
            }
            assert!(!fits(&l, "Mitteilung von heute"), "{few}");
        }
        let learn = |docs: &[Features], has: &dyn Fn(usize) -> bool| {
            Label::learn(5, docs, known.len(), has)
        };
        assert!(learn(&docs, &|i| i < 2).is_none(), "two are too few");
        assert!(learn(&docs, &|_| true).is_none(), "nothing to tell it from");
        // given as the dice fell: better not at all than wrong
        let dice = learn(&docs, &|i| mixed(i, 7).is_multiple_of(11));
        let given = |l: Label| texts.iter().filter(|t| fits(&l, t)).count();
        assert!(dice.map_or(0, given) < 12);
    }

    #[test]
    fn who_it_is_from_counts() {
        let from = |i: usize| Some(1 + i as i64 % 3);
        let text = |i| format!("Ein Brief mit der Nummer {}", mixed(i, 1) % 9000);
        let mut docs: Vec<Features> = (0..60).map(|i| read(&text(i), from(i))).collect();
        let known = Known::learn(&mut docs);
        let l = Label::learn(5, &docs, known.len(), |i| from(i) == Some(1)).unwrap();
        let fits = |from| {
            fitting(
                std::slice::from_ref(&l),
                &known.place(&read(&text(99), from)),
            )
        };
        assert_eq!(fits(Some(1)), [5]);
        assert!(fits(Some(2)).is_empty() && fits(None).is_empty());
    }

    #[test]
    fn tells_which_of_several_it_is() {
        let words = ["Rechnung", "Vertrag", "Kontoauszug"];
        let texts: Vec<String> = (0..60)
            .map(|i| format!("{} Zeichen {}", words[i % 3], mixed(i, 1) % 9000))
            .collect();
        let (known, docs) = learned(&texts);
        // the third is not given by itself, and some were not filed
        let of = |i: usize| (!i.is_multiple_of(7)).then_some([10, 20, 30][i % 3]);
        let x = |t: &str| known.place(&read(t, None));
        for few in [20, 60] {
            let l = Kind::learn(&docs[..few], known.len(), &[10, 20], of);
            assert_eq!(l.fits(&x("Rechnung")), Some(10), "{few}");
            assert_eq!(l.fits(&x("Vertrag Zeichen 5")), Some(20), "{few}");
            assert_eq!(l.fits(&x("Kontoauszug")), None, "not to be given");
            assert_eq!(l.fits(&x("Zeichen")), None, "says nothing");
            // the best first, also if it is not sure, but none that is not to be given
            let l = l.likely(&x("Mietvertrag"), 3);
            assert_eq!((l[0], l.len()), (20, 2), "{few}");
        }
        // one label only, or given as the dice fell
        assert!(
            Kind::learn(&docs, known.len(), &[10], |_| Some(10))
                .labels
                .is_empty()
        );
        let dice = Kind::learn(&docs, known.len(), &[0, 1, 2, 3], |i| {
            Some(mixed(i, 7) as i64 & 3)
        });
        let new = (0..60).map(|i| x(&format!("Zeichen {}", mixed(i, 9) % 9000)));
        assert!(new.filter(|d| dice.fits(d).is_some()).count() < 12);
    }
}
