//! The order of names, for the server and the app alike: the way a person would sort them.
use std::cmp::Ordering;

/// The SQLite collation of this order (`ORDER BY name COLLATE names`). Only for sorting: an index or a table
/// that used it could not be opened by other programs.
pub const COLLATION: &str = "names";

/// The letters from À to ſ (U+00C0 to U+017F) without what is above, below or through them.
const PLAIN: &str = concat!(
    "aaaaaaæceeeeiiiidnooooo×ouuuuyþßaaaaaaæceeeeiiiidnooooo÷ouuuuyþy",
    "aaaaaaccccccccddddeeeeeeeeeegggggggghhhhiiiiiiiiiiĳĳjjkkkllllllllllnnnnnnnnnooooooœœ",
    "rrrrrrssssssssttttttuuuuuuuuuuuuwwyyyzzzzzzs",
);

/// What a character counts as; two for those that stand for two letters, none for a loose accent.
fn plain(c: char) -> [Option<char>; 2] {
    let c = match c {
        '\0'..='\x7f' => return [Some(c.to_ascii_lowercase()), None],
        // text from a Mac may have the accents as characters of their own
        '\u{300}'..='\u{36f}' => return [None, None],
        'À'..='ſ' => PLAIN.chars().nth(c as usize - 0xc0).unwrap_or(c),
        'Ș' | 'ș' => 's',
        'Ț' | 'ț' => 't',
        'ẞ' => 'ß',
        _ => c.to_lowercase().next().unwrap_or(c),
    };
    match c {
        'ß' => [Some('s'), Some('s')],
        'æ' => [Some('a'), Some('e')],
        'œ' => [Some('o'), Some('e')],
        'ĳ' => [Some('i'), Some('j')],
        c => [Some(c), None],
    }
}

/// A word without upper case and accents, as the search index of the app has it.
pub fn fold(s: &str) -> String {
    s.chars()
        .flat_map(|c| match c {
            // two letters for sorting, one for searching
            'ß' | 'ẞ' => [Some('ß'), None],
            'æ' | 'Æ' => [Some('æ'), None],
            'œ' | 'Œ' => [Some('œ'), None],
            c => plain(c),
        })
        .flatten()
        .collect()
}

/// Upper and lower case and accents make no difference ("Österreich" stands between "Orange" and "Otto"),
/// and numbers count by their value ("Invoice 2" comes before "Invoice 10").
pub fn compare(a: &str, b: &str) -> Ordering {
    let mut a = a.chars().flat_map(plain).flatten().peekable();
    let mut b = b.chars().flat_map(plain).flatten().peekable();
    let digit = |c: Option<&char>| c.is_some_and(char::is_ascii_digit);
    loop {
        if digit(a.peek()) && digit(b.peek()) {
            while a.next_if_eq(&'0').is_some() {}
            while b.next_if_eq(&'0').is_some() {}
            // of two numbers the one with more digits is higher, else the first digit that differs decides
            let mut first = Ordering::Equal;
            loop {
                match (
                    a.next_if(char::is_ascii_digit),
                    b.next_if(char::is_ascii_digit),
                ) {
                    (Some(x), Some(y)) => first = first.then(x.cmp(&y)),
                    (Some(_), None) => return Ordering::Greater,
                    (None, Some(_)) => return Ordering::Less,
                    (None, None) => break,
                }
            }
            if first.is_ne() {
                return first;
            }
            continue;
        }
        match (a.next(), b.next()) {
            (None, None) => return Ordering::Equal,
            (x, y) if x == y => {}
            (x, y) => return x.cmp(&y),
        }
    }
}

/// A text whose plain order is that of `compare`: for long lists, where each name is compared many times.
#[allow(dead_code)] // the server has no use for it
pub fn key(name: &str) -> String {
    let mut out = String::with_capacity(name.len() + 4);
    let mut l = name.chars().flat_map(plain).flatten().peekable();
    while let Some(c) = l.next() {
        if !c.is_ascii_digit() {
            out.push(c);
            continue;
        }
        // among other characters a number stands where digits do; among numbers the longer one is higher
        let mut number = String::new();
        let mut next = Some(c);
        while let Some(c) = next {
            if !(number.is_empty() && c == '0') {
                number.push(c);
            }
            next = l.next_if(char::is_ascii_digit);
        }
        out.push('0');
        out.push(char::from_u32(number.len() as u32 + 1).unwrap_or(char::MAX));
        out += &number;
    }
    out
}

/// The pattern of a `LIKE`. SQLite's own takes only A to Z for a to z, and would not find "Österreich" for "öster".
struct Like(Vec<Part>);

enum Part {
    Any,
    One,
    Char(char),
}

/// Letters beyond ASCII stay beyond it, which `Like::next` relies on: the sign for Kelvin is no k.
fn small(c: char) -> char {
    if c.is_ascii() {
        return c.to_ascii_lowercase();
    }
    let small = c.to_lowercase().next();
    small.filter(|s| !s.is_ascii()).unwrap_or(c)
}

impl Like {
    fn new(pattern: &str, escape: Option<char>) -> Self {
        let mut chars = pattern.chars();
        let mut parts = vec![];
        while let Some(c) = chars.next() {
            parts.push(match c {
                c if Some(c) == escape => match chars.next() {
                    Some(c) => Part::Char(small(c)),
                    None => break,
                },
                '%' if matches!(parts.last(), Some(Part::Any)) => continue,
                '%' => Part::Any,
                '_' => Part::One,
                c => Part::Char(small(c)),
            });
        }
        Like(parts)
    }

    /// The next place in the text where the part `at` can fit. This is where long texts are gone through, so it looks at
    /// bytes.
    fn next<'a>(&self, at: usize, text: &'a str) -> Option<&'a str> {
        let bytes = text.as_bytes();
        let from = match self.0.get(at) {
            Some(Part::Char(p)) if p.is_ascii() => {
                let (a, b) = (*p as u8, p.to_ascii_uppercase() as u8);
                bytes.iter().position(|c| *c == a || *c == b)?
            }
            Some(Part::Char(_)) => bytes.iter().position(|c| !c.is_ascii())?,
            _ => 0,
        };
        Some(&text[from..])
    }

    fn fits(&self, text: &str) -> bool {
        let mut text = text.chars();
        let mut at = 0;
        // after the last %: from where to go on if what follows does not fit here
        let mut again: Option<(usize, std::str::Chars)> = None;
        loop {
            let part = self.0.get(at);
            if let Some(Part::Any) = part {
                at += 1;
                if at == self.0.len() {
                    return true;
                }
                let Some(rest) = self.next(at, text.as_str()) else {
                    return false;
                };
                text = rest.chars();
                again = Some((at, text.clone()));
                continue;
            }
            let fits = match (part, text.next()) {
                (None, None) => return true,
                (Some(_), None) => return false,
                (Some(Part::Char(p)), Some(c)) => small(c) == *p,
                (Some(_), Some(_)) => true,
                (None, Some(_)) => false,
            };
            if fits {
                at += 1;
                continue;
            }
            let Some((from, rest)) = &mut again else {
                return false;
            };
            if rest.next().is_none() {
                return false;
            }
            let Some(next) = self.next(*from, rest.as_str()) else {
                return false;
            };
            *rest = next.chars();
            (at, text) = (*from, rest.clone());
        }
    }
}

/// Has `LIKE` in this connection take the small and the capital form of every letter for the same.
pub fn like_for_all_letters(db: &rusqlite::Connection) -> rusqlite::Result<()> {
    use rusqlite::{functions::FunctionFlags, types::ValueRef};
    fn text(v: ValueRef<'_>) -> Option<std::borrow::Cow<'_, str>> {
        Some(match v {
            ValueRef::Null => return None,
            ValueRef::Integer(n) => n.to_string().into(),
            ValueRef::Real(n) => format!("{n:?}").into(),
            ValueRef::Text(b) | ValueRef::Blob(b) => String::from_utf8_lossy(b),
        })
    }
    // `text LIKE pattern ESCAPE escape` is `like(pattern, text, escape)`
    for args in [2, 3] {
        db.create_scalar_function(
            "like",
            args,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            move |c| {
                let escape = match args {
                    3 => text(c.get_raw(2)).and_then(|e| e.chars().next()),
                    _ => None,
                };
                // kept for the next row
                let like = c.get_or_create_aux(0, |p| {
                    Ok::<_, rusqlite::Error>(text(p).map(|p| Like::new(&p, escape)))
                })?;
                Ok(match (like.as_ref(), text(c.get_raw(1))) {
                    (Some(l), Some(t)) => Some(l.fits(&t)),
                    _ => None,
                })
            },
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_the_order_of_names() {
        let l = "| |0|00|007|7|7a|07b|10|10 a|1.5|2|-1|a|A|ä|a1|a01|a2|a10|a10b|a9999999999999999999999|\
             a10000000000000000000000|Ärzte|arzte 2|ß|ss|ssa|Æ|ae|aé|Invoice 2|Invoice 10|invoice 02 b|\
             Österreich|Orange|Otto|#|~|日本|日本 2|日本 10|e\u{301}|é";
        let l: Vec<&str> = l.split('|').collect();
        for a in &l {
            for b in &l {
                assert_eq!(key(a).cmp(&key(b)), compare(a, b), "{a:?} and {b:?}");
            }
        }
    }

    #[test]
    fn like_knows_all_letters() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        let ask = |sql: &str| -> Option<bool> {
            let sql = format!("SELECT {sql}");
            db.query_row(&sql, [], |r| r.get(0)).unwrap()
        };
        assert_eq!(ask("'Österreich' LIKE 'öster%'"), Some(false));
        // whatever has only letters from A to Z is as it was
        let plain = [
            "'abcabd' LIKE '%ABD'",
            "'abcabd' LIKE '%ab_'",
            "'abc' LIKE 'ab'",
            "'abc' LIKE 'abc_'",
            "'abc' LIKE '%%c%'",
            "'' LIKE '%'",
            "'' LIKE ''",
            "'' LIKE '_'",
            "'a%c' LIKE '%\\%_' ESCAPE '\\'",
            "'abc' LIKE 'a\\%c' ESCAPE '\\'",
            "'a\\c' LIKE 'a\\\\c' ESCAPE '\\'",
            "'aab' LIKE 'a%ab%b'",
            "'mississippi' LIKE 'm%iss%ip%i'",
            "12.5 LIKE '%2.5'",
            "12.0 LIKE '12.0'",
            "125 LIKE '12_'",
            "NULL LIKE '%'",
            "'a' LIKE NULL",
        ];
        let before = plain.map(ask);
        like_for_all_letters(&db).unwrap();
        for (sql, before) in plain.iter().zip(before) {
            assert_eq!(ask(sql), before, "{sql}");
        }
        for yes in [
            "'Österreich' LIKE 'öster%'",
            "'Bericht Übergabe' LIKE '%ÜBERGABE'",
            "'ЖУРНАЛ' LIKE '%урн%'",
            "'ä' LIKE '_'",
            "'ßä xÄÖ' LIKE '%äö'",
        ] {
            assert_eq!(ask(yes), Some(true), "{yes}");
        }
        // an accent still makes a difference
        assert_eq!(ask("'Osterreich' LIKE 'Öster%'"), Some(false));
    }

    fn sorted(mut l: Vec<&str>) -> Vec<&str> {
        l.sort_by(|a, b| compare(a, b));
        l
    }

    #[test]
    fn every_letter_has_its_plain_one() {
        assert_eq!(PLAIN.chars().count(), 0x180 - 0xc0);
        let at = |c: char| plain(c)[0].unwrap();
        for (c, p) in [
            ('À', 'a'),
            ('Ö', 'o'),
            ('Ø', 'o'),
            ('ö', 'o'),
            ('ÿ', 'y'),
            ('Ā', 'a'),
            ('Ď', 'd'),
            ('đ', 'd'),
            ('Ě', 'e'),
            ('ğ', 'g'),
            ('ħ', 'h'),
            ('İ', 'i'),
            ('ı', 'i'),
            ('Ĵ', 'j'),
            ('ĸ', 'k'),
            ('Ł', 'l'),
            ('ł', 'l'),
            ('Ń', 'n'),
            ('ŋ', 'n'),
            ('Ō', 'o'),
            ('ő', 'o'),
            ('Ŕ', 'r'),
            ('ř', 'r'),
            ('Ś', 's'),
            ('š', 's'),
            ('Ţ', 't'),
            ('ŧ', 't'),
            ('Ũ', 'u'),
            ('ų', 'u'),
            ('Ŵ', 'w'),
            ('Ŷ', 'y'),
            ('Ÿ', 'y'),
            ('Ź', 'z'),
            ('ž', 'z'),
            ('ſ', 's'),
        ] {
            assert_eq!(at(c), p, "{c}");
        }
    }

    #[test]
    fn umlauts_and_case_stand_where_people_look_for_them() {
        assert_eq!(
            sorted(vec![
                "Zoo",
                "Österreichische Post",
                "otto",
                "Orange",
                "ärzte",
                "Apotheke",
                "Straße 2",
                "Strasse 1"
            ]),
            [
                "Apotheke",
                "ärzte",
                "Orange",
                "Österreichische Post",
                "otto",
                "Strasse 1",
                "Straße 2",
                "Zoo"
            ]
        );
        assert_eq!(compare("O\u{308}BB", "öbb"), Ordering::Equal);
        assert_eq!(compare("Дом", "дом"), Ordering::Equal);
    }

    #[test]
    fn numbers_count_by_their_value() {
        assert_eq!(
            sorted(vec![
                "Invoice 10",
                "Invoice 2",
                "Invoice 1b",
                "Invoice 1",
                "Invoice",
                "10",
                "9"
            ]),
            [
                "9",
                "10",
                "Invoice",
                "Invoice 1",
                "Invoice 1b",
                "Invoice 2",
                "Invoice 10"
            ]
        );
        assert_eq!(compare("7 a", "007 b"), Ordering::Less);
        assert_eq!(compare("2024-02-01", "2024-10-01"), Ordering::Less);
        // longer than any number type
        let (x, y) = ("9".repeat(40), format!("1{}", "0".repeat(40)));
        assert_eq!(compare(&x, &y), Ordering::Less);
        assert_eq!(compare("", "0"), Ordering::Less);
    }

    /// Sorting relies on it: whatever is compared, the answers have to fit together.
    #[test]
    fn the_answers_fit_together() {
        let l = [
            "", "0", "00", "1", "01a", "10", "2", "a", "A1", "a01", "ä2", "ß", "ss", "s", "-", "é",
            "z", "\u{301}",
        ];
        for a in l {
            for b in l {
                assert_eq!(compare(a, b), compare(b, a).reverse(), "{a} {b}");
                for c in l {
                    if compare(a, b).is_le() && compare(b, c).is_le() {
                        assert!(compare(a, c).is_le(), "{a} {b} {c}");
                    }
                }
            }
        }
    }
}
