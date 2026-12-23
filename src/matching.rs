//! Automatic matching: none / any / all / literal / regex / fuzzy / auto.
use regex::{Regex, RegexBuilder};

pub const NONE: i64 = 0;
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

fn word_regex(word: &str, insensitive: bool) -> Option<Regex> {
    let esc = regex::escape(word).replace(' ', r"\s+");
    compile_regex(&format!(r"\b{esc}\b"), insensitive).ok()
}

/// `partial_ratio`-style fuzzy test: best window similarity >= 90%.
fn fuzzy(pattern: &str, text: &str, insensitive: bool) -> bool {
    let (p, t) = if insensitive {
        (pattern.to_lowercase(), text.to_lowercase())
    } else {
        (pattern.to_string(), text.to_string())
    };
    let p: Vec<char> = p.chars().collect();
    let t: Vec<char> = t.chars().collect();
    // the work grows with the square of the pattern's length
    if p.is_empty() || p.len() > 2 * MAX_PATTERN {
        return false;
    }
    if t.len() <= p.len() {
        return similarity(&p, &t) >= 0.9;
    }
    let mut i = 0;
    while i + p.len() <= t.len() {
        if similarity(&p, &t[i..i + p.len()]) >= 0.9 {
            return true;
        }
        i += 1;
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

/// Returns whether `text` matches the rule. `AUTO` and `NONE` never match here.
pub fn matches(algorithm: i64, pattern: &str, insensitive: bool, text: &str) -> bool {
    if pattern.trim().is_empty() && algorithm != NONE && algorithm != AUTO {
        return false;
    }
    match algorithm {
        ANY => tokens(pattern)
            .iter()
            .any(|w| word_regex(w, insensitive).is_some_and(|r| r.is_match(text))),
        ALL => {
            let t = tokens(pattern);
            !t.is_empty()
                && t.iter()
                    .all(|w| word_regex(w, insensitive).is_some_and(|r| r.is_match(text)))
        }
        LITERAL => word_regex(pattern.trim(), insensitive).is_some_and(|r| r.is_match(text)),
        REGEX => compile_regex(pattern, insensitive).is_ok_and(|r| r.is_match(text)),
        FUZZY => fuzzy(pattern, text, insensitive),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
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
        assert!(compile_regex("(", true).is_err());
    }
}
