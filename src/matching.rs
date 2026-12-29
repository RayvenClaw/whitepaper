//! Automatic matching: none / any / all / literal / regex / fuzzy / auto.
use regex::{Regex, RegexBuilder};

pub const ANY: i64 = 1;
pub const ALL: i64 = 2;
pub const LITERAL: i64 = 3;
pub const REGEX: i64 = 4;
pub const FUZZY: i64 = 5;
pub const AUTO: i64 = 6;

/// Longest pattern accepted, in characters.
pub const MAX_PATTERN: usize = 256;

pub fn compile_regex(pattern: &str, insensitive: bool) -> Result<Regex, regex::Error> {
    RegexBuilder::new(pattern)
        .case_insensitive(insensitive)
        .size_limit(1 << 20)
        .build()
}

/// Split into words, honouring double/single-quoted phrases.
fn tokens(pattern: &str) -> Vec<String> {
    let mut out = vec![];
    let mut cur = String::new();
    let mut quote: Option<char> = None;
    for c in pattern.chars() {
        match (quote, c) {
            (None, '"' | '\'') => quote = Some(c),
            (Some(q), c) if c == q => {
                quote = None;
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            (None, c) if c.is_whitespace() => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            (_, c) => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// One of these, as a whole word.
fn words_regex(words: &[String], insensitive: bool) -> Option<Regex> {
    let any: Vec<String> = words
        .iter()
        .map(|w| regex::escape(w).replace(' ', r"\s+"))
        .collect();
    compile_regex(&format!(r"\b(?:{})\b", any.join("|")), insensitive).ok()
}

/// `partial_ratio`-style fuzzy test: best window similarity >= 90%.
fn fuzzy(p: &[char], text: &str, insensitive: bool) -> bool {
    let t: Vec<char> = if insensitive {
        text.to_lowercase().chars().collect()
    } else {
        text.chars().collect()
    };
    // the work grows with the square of the pattern's length
    if p.is_empty() || p.len() > 2 * MAX_PATTERN {
        return false;
    }
    if t.len() <= p.len() {
        return similarity(p, &t) >= 0.9;
    }
    // where a piece of any length ends that is as much alike; only there it is worth a closer look
    let allowed = p.len() / 10;
    let mut row: Vec<usize> = (0..=p.len()).collect();
    for (end, c) in t.iter().enumerate() {
        let mut before = row[0];
        for j in 1..=p.len() {
            let here = (before + usize::from(p[j - 1] != *c))
                .min(row[j] + 1)
                .min(row[j - 1] + 1);
            before = std::mem::replace(&mut row[j], here);
        }
        if row[p.len()] <= allowed
            && end + 1 >= p.len()
            && similarity(p, &t[end + 1 - p.len()..=end]) >= 0.9
        {
            return true;
        }
    }
    false
}

fn similarity(a: &[char], b: &[char]) -> f64 {
    let (n, m) = (a.len(), b.len());
    if n == 0 && m == 0 {
        return 1.0;
    }
    let mut prev: Vec<usize> = (0..=m).collect();
    for i in 1..=n {
        let mut cur = vec![i; m + 1];
        for j in 1..=m {
            let c = usize::from(a[i - 1] != b[j - 1]);
            cur[j] = (prev[j] + 1).min(cur[j - 1] + 1).min(prev[j - 1] + c);
        }
        prev = cur;
    }
    1.0 - prev[m] as f64 / n.max(m) as f64
}

/// A rule that is ready to be used, as often as needed.
pub enum Rule {
    /// All of these have to be there.
    Words(Vec<Regex>),
    Fuzzy(Vec<char>, bool),
}

impl Rule {
    /// `None` if there is nothing to look for, as with `NONE` and `AUTO`.
    pub fn new(algorithm: i64, pattern: &str, insensitive: bool) -> Option<Self> {
        if pattern.trim().is_empty() {
            return None;
        }
        let one = |w: &[String]| words_regex(w, insensitive);
        let all = match algorithm {
            ANY => vec![one(&some_words(pattern)?)?],
            ALL => (some_words(pattern)?.chunks(1))
                .map(one)
                .collect::<Option<_>>()?,
            LITERAL => vec![one(&[pattern.trim().to_string()])?],
            REGEX => vec![compile_regex(pattern, insensitive).ok()?],
            FUZZY if insensitive => {
                return Some(Self::Fuzzy(pattern.to_lowercase().chars().collect(), true));
            }
            FUZZY => return Some(Self::Fuzzy(pattern.chars().collect(), false)),
            _ => return None,
        };
        Some(Self::Words(all))
    }

    pub fn matches(&self, text: &str) -> bool {
        match self {
            Self::Words(all) => all.iter().all(|r| r.is_match(text)),
            Self::Fuzzy(p, insensitive) => {
                let end = text.char_indices().nth(8000).map_or(text.len(), |(i, _)| i);
                fuzzy(p, &text[..end], *insensitive)
            }
        }
    }
}

fn some_words(pattern: &str) -> Option<Vec<String>> {
    Some(tokens(pattern)).filter(|t| !t.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    fn matches(algorithm: i64, pattern: &str, insensitive: bool, text: &str) -> bool {
        Rule::new(algorithm, pattern, insensitive).is_some_and(|r| r.matches(text))
    }

    #[test]
    fn a_closer_look_misses_nothing() {
        let p: Vec<char> = "abcabcddabcabcabcdab".chars().collect();
        let mut seed = 1u32;
        let mut n = 0;
        for _ in 0..3000 {
            let mut t: Vec<char> = "ddcdcacabcabcddabcabcabcdabbdbabd".chars().collect();
            for _ in 0..4 {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let (at, c) = (
                    (seed >> 16) as usize % t.len(),
                    ['a', 'b', 'c', 'd'][(seed >> 8) as usize % 4],
                );
                match seed >> 30 {
                    0 => t[at] = c,
                    1 => t.insert(at, c),
                    _ => drop(t.remove(at)),
                }
            }
            let slow = t.windows(p.len()).any(|w| similarity(&p, w) >= 0.9);
            n += usize::from(slow);
            assert_eq!(
                fuzzy(&p, &t.iter().collect::<String>(), false),
                slow,
                "{t:?}"
            );
        }
        assert!((300..2700).contains(&n), "{n}");
    }

    #[test]
    fn algos() {
        assert!(matches(ANY, "foo bar", true, "A Bar here"));
        assert!(!matches(ALL, "foo bar", true, "only bar"));
        assert!(matches(ALL, "foo bar", true, "bar and FOO"));
        assert!(matches(LITERAL, "ACME GmbH", true, "from acme  gmbh today"));
        assert!(matches(REGEX, r"ACME\s+GmbH", true, "ACME  GmbH"));
        assert!(matches(
            FUZZY,
            "correspondence",
            true,
            "your correspondense is attached"
        ));
        assert!(!matches(
            FUZZY,
            "correspondence",
            true,
            "completely unrelated text"
        ));
        assert!(!matches(ANY, "cat", true, "concatenate"));
        assert!(matches(ANY, "cat \"big dog\"", true, "a big  dog"));
        assert!(!matches(ANY, "\"\"", true, "text"));
        assert!(!matches(0, "text", true, "text") && !matches(AUTO, "text", true, "text"));
        assert!(compile_regex("(", true).is_err());
    }
}
