//! Who a document is from: by the names of the correspondents, and by the words that only the letters of one of them have,
//! such as its address, its numbers and those it gave the customer.
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

/// What is known of the letters of one correspondent.
#[derive(Serialize, Deserialize, Default, Clone, Debug)]
pub struct Sender {
    pub id: i64,
    /// Documents that have a correspondent and this one's name in the text, and how many of them are from it.
    pub named: u32,
    pub right: u32,
    /// Words that tell it from the others, and how much each says.
    pub words: Vec<(String, f32)>,
    /// What the words of one of its letters come to on average.
    pub usual: f32,
}

/// Most words kept for one correspondent.
const TELLING: usize = 60;
/// How many times as often a word has to be in the letters of one correspondent as in those of the others. With less, the
/// words of a subject count, and every power company looks like the one that is known.
const OFTENER: f32 = 20.0;
/// How much of what its letters usually have must be there.
const ALIKE: f32 = 0.6;
/// How often a name has to be right.
const RIGHT: f32 = 0.5;

/// What stands behind the name of a company and is often left out.
const FORMS: &[&str] = &[
    "ab", "ag", "bv", "co", "corp", "e", "eg", "ev", "gesmbh", "gmbh", "inc", "kg", "kgaa", "llc",
    "ltd", "mbh", "nv", "og", "ohg", "plc", "sa", "sarl", "se", "spa", "srl", "ug", "v",
];

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .filter(|w| !w.is_empty())
        .map(|w| w.to_lowercase().replace('ß', "ss"))
}

/// The names to look for, by their first word.
#[derive(Default)]
pub struct Names(HashMap<String, Vec<(i64, Vec<String>)>>);

impl Names {
    pub fn new<'a>(names: impl IntoIterator<Item = (i64, &'a str)>) -> Self {
        let mut all = Self::default();
        for (id, name) in names {
            let mut name: Vec<String> = words(name).collect();
            let long = |w: &[String]| w.iter().map(|w| w.chars().count()).sum::<usize>();
            while let Some((last, rest)) = name.split_last()
                && FORMS.contains(&last.as_str())
                && long(rest) >= 3
            {
                name.pop();
            }
            // "A1" is on every other form
            if long(&name) < 3 {
                continue;
            }
            // as in the address of its web site
            if name.len() > 1 && long(&name) >= 6 {
                let one = name.concat();
                all.0.entry(one.clone()).or_default().push((id, vec![one]));
            }
            all.0.entry(name[0].clone()).or_default().push((id, name));
        }
        all
    }

    /// Whose names are in the text, the first one there first.
    pub fn found(&self, text: &str) -> Vec<i64> {
        let mut all: Vec<String> = vec![];
        for line in text.lines() {
            let from = all.len();
            all.extend(words(line));
            // the bank a bill is to be paid to did not send it
            if line.len() < 200 && all[from..].iter().any(|w| w == "iban" || w == "bic") {
                all.truncate(from);
                all.push(String::new());
            }
        }
        let mut found = vec![];
        for (i, w) in all.iter().enumerate() {
            for (id, name) in self.0.get(w).into_iter().flatten() {
                if all[i..].starts_with(name) && !found.contains(id) {
                    found.push(*id);
                }
            }
        }
        found
    }
}

/// The words that tell one correspondent from the others. `with` says in how many of its `n` documents each word is, and
/// `others` in how many of the `rest` documents that are from somebody else.
pub fn learn<'a>(
    id: i64,
    n: u32,
    rest: u32,
    with: impl Iterator<Item = (&'a str, u32, u32)>,
) -> Sender {
    let mut telling: Vec<(&str, f32, f32)> = with
        // what is in one letter only is its date, its amount or its subject
        .filter(|(_, own, _)| *own >= 2)
        .filter_map(|(w, own, others)| {
            let here = (own as f32 + 0.5) / (n as f32 + 1.0);
            let there = (others as f32 + 0.5) / (rest as f32 + 1.0);
            let says = (here / there).ln();
            (says > OFTENER.ln()).then_some((w, here, says))
        })
        .collect();
    telling.sort_by(|a, b| (b.1 * b.2).total_cmp(&(a.1 * a.2)).then(a.0.cmp(b.0)));
    telling.truncate(TELLING);
    Sender {
        id,
        usual: telling.iter().map(|(_, here, says)| here * says).sum(),
        words: telling
            .into_iter()
            .map(|(w, _, says)| (w.to_string(), says))
            .collect(),
        ..Default::default()
    }
}

/// Who sent it, if that is clear enough. `named` are those whose names are in the text, `has` are its words.
pub fn guess(known: &[&Sender], named: &[i64], has: &HashSet<String>) -> Option<i64> {
    let mut alike: Vec<(i64, f32)> = known
        .iter()
        // a handful of words can be there by chance
        .filter(|s| s.words.len() >= 5)
        .map(|s| {
            let sum: f32 = s
                .words
                .iter()
                .filter(|(w, _)| has.contains(w))
                .map(|(_, says)| says)
                .sum();
            (s.id, (sum / s.usual).min(0.95))
        })
        .collect();
    alike.sort_by(|a, b| b.1.total_cmp(&a.1));
    let clear = match alike[..] {
        [a, b, ..] => a.1 > ALIKE && b.1 < 0.7 * a.1,
        [a] => a.1 > ALIKE,
        [] => false,
    };
    let alike = alike.first().copied().filter(|_| clear);
    let mut best: Option<(i64, f32)> = alike;
    for id in named {
        // somebody many letters mention is not the one who sent them
        let (named, right) = known
            .iter()
            .find(|s| s.id == *id)
            .map_or((0, 0), |s| (s.named, s.right));
        let mut p = (right as f32 + 3.0) / (named as f32 + 4.0);
        if p <= RIGHT {
            continue;
        }
        if let Some((_, q)) = alike.filter(|(a, _)| a == id) {
            p = 1.0 - (1.0 - p) * (1.0 - q);
        }
        if best.is_none_or(|(_, b)| p > b) {
            best = Some((*id, p));
        }
    }
    best.map(|(id, _)| id)
}

/// The name of a company in the text that nobody has made a correspondent of yet: what stands in front of its legal form. The
/// one that is there most often, and at the top before the bottom.
pub fn stranger(text: &str) -> Option<String> {
    // as they are written: "5 kg" is no company
    const WRITTEN: &[&str] = &[
        "GmbH", "GMBH", "GesmbH", "mbH", "AG", "KG", "KGaA", "OG", "OHG", "SE", "eG", "e.U.",
        "e.V.", "UG", "Ltd", "LTD", "Limited", "LLC", "Inc", "INC", "Corp", "PLC", "plc", "S.A.",
        "SA", "S.p.A.", "S.r.l.", "B.V.", "BV", "AB",
    ];
    const NOT_FIRST: &[&str] = &[
        "Firma",
        "Fa.",
        "Die",
        "Der",
        "Das",
        "An",
        "Von",
        "Bei",
        "The",
        "From",
        "To",
        "Ihre",
        "Unsere",
        "Copyright",
        "und",
        "and",
        "of",
        "für",
        "der",
        "die",
        "&",
        "Sehr",
        "Dear",
    ];
    let plain = |w: &str| w.trim_matches(|c: char| ",;:|()©".contains(c)).to_string();
    let starts = |w: &str| {
        w.chars()
            .next()
            .is_some_and(|c| c.is_uppercase() || c.is_ascii_digit())
    };
    let is_form = |w: &str| {
        WRITTEN
            .iter()
            .any(|f| *f == w || w.strip_suffix('.') == Some(f))
    };
    let mut found: Vec<(Vec<String>, String, u32)> = vec![];
    for line in text.lines().take(400) {
        if words(line).any(|w| w == "iban" || w == "bic") {
            continue;
        }
        let l: Vec<&str> = line.split_whitespace().take(100).collect();
        for (i, w) in l.iter().enumerate().skip(1) {
            let company = |w: &str| {
                w.chars().filter(|c| c.is_alphabetic()).count() >= 2
                    && w.chars().any(char::is_uppercase)
            };
            if !is_form(&plain(w)) || !company(l[i - 1]) || is_form(&plain(l[i - 1])) {
                continue;
            }
            let mut from = i;
            while from > 0 && i - from < 5 {
                let w = l[from - 1];
                // a name ends where something else does
                if w.ends_with([',', ';', ':', '|', '·'])
                    || !(starts(w) || ["&", "und", "and", "of", "für", "der"].contains(&w))
                {
                    break;
                }
                from -= 1;
            }
            while from < i && NOT_FIRST.contains(&l[from]) {
                from += 1;
            }
            let mut to = i + 1;
            // "GmbH & Co. KG"
            if l.get(to) == Some(&"&") && l.get(to + 1).is_some_and(|w| w.starts_with("Co")) {
                to += 2;
                to += usize::from(l.get(to).is_some_and(|w| is_form(&plain(w))));
            }
            let name = plain(&l[from..to].join(" "));
            let key: Vec<String> = words(&name).collect();
            if from == i || !(3..=100).contains(&name.chars().count()) {
                continue;
            }
            match found.iter_mut().find(|(k, _, _)| *k == key) {
                Some(f) => f.2 += 1,
                None => found.push((key, name, 1)),
            }
        }
    }
    // the first of those that are there most often
    let most = found.iter().map(|f| f.2).max()?;
    found.into_iter().find(|f| f.2 == most).map(|f| f.1)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_in_a_text() {
        let names = Names::new([
            (1, "Stadtwerke München GmbH"),
            (2, "Erste Bank"),
            (3, "A1"),
            (4, "Müller & Co. KG"),
            (5, "Wien Energie"),
            (6, "Straßenbau Huber"),
            (7, "AG"),
        ]);
        for (text, found) in [
            ("STADTWERKE\nMÜNCHEN\nIhre Rechnung", vec![1]),
            ("Stadtwerke Augsburg, München", vec![]),
            ("Rechnung der Müller", vec![4]),
            ("Müllers Mühle", vec![]),
            ("Fragen? info@wienenergie.at", vec![5]),
            ("STRASSENBAU HUBER", vec![6]),
            ("Tarif A1, Tele AG", vec![]),
            // the bank is where the money goes, not who asks for it
            ("Wien Energie\nErste Bank, IBAN AT12 3456", vec![5]),
            ("Erste Bank\nKontoauszug\nWien Energie", vec![2, 5]),
        ] {
            assert_eq!(names.found(text), found, "{text}");
        }
    }

    #[test]
    fn a_company_nobody_knows() {
        for (text, name) in [
            (
                "Huber Bau GmbH\nLinz\nSehr geehrter Herr Muster,",
                Some("Huber Bau GmbH"),
            ),
            (
                "An die Firma Huber & Söhne OG, Wien",
                Some("Huber & Söhne OG"),
            ),
            (
                "Müller Technik GmbH & Co. KG\nRechnung",
                Some("Müller Technik GmbH & Co. KG"),
            ),
            (
                "Versand: Paket AG\nBlumen Rosi e.U.\nDanke, Blumen Rosi e.U.",
                Some("Blumen Rosi e.U."),
            ),
            ("Acme Tools Ltd.\nInvoice", Some("Acme Tools Ltd.")),
            ("Erste Bank AG, IBAN AT12 3456", None),
            ("Mehl 5 KG, 12 KG, das kostet mit GmbH nichts", None),
            ("Stiege 2, 3. OG", None),
            ("Liebe Oma, danke!", None),
        ] {
            assert_eq!(stranger(text).as_deref(), name, "{text}");
        }
    }

    #[test]
    fn a_name_counts_as_much_as_it_was_right() {
        let known = |named, right| Sender {
            id: 1,
            named,
            right,
            ..Default::default()
        };
        let who = |known: &[&Sender]| guess(known, &[1], &HashSet::new());
        assert_eq!(who(&[]), Some(1), "made a moment ago");
        assert_eq!(who(&[&known(10, 9)]), Some(1));
        // the name of the one who gets all the letters
        assert_eq!(who(&[&known(30, 1)]), None);
    }
}
