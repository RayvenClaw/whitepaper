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
#[allow(dead_code)] // the server has no use for it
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
