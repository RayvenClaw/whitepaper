//! Dates in the text of a document, and which of them is its own: not when something is due, and not when somebody was born.
use anyhow::Result;
use chrono::{Datelike, Duration, NaiveDate, Utc};
use regex::{Captures, Regex};
use std::{collections::HashSet, sync::OnceLock};

/// The month a name stands for, in English and German; Austrian ones ("Jänner", "Feber"), too. The beginning is enough.
fn month_of(name: &str) -> Option<u32> {
    let start: String = name
        .chars()
        .flat_map(char::to_lowercase)
        .map(|c| if c == 'ä' { 'a' } else { c })
        .take(3)
        .collect();
    Some(match start.as_str() {
        "jan" => 1,
        "feb" => 2,
        "mar" => 3,
        "apr" => 4,
        "may" | "mai" => 5,
        "jun" => 6,
        "jul" => 7,
        "aug" => 8,
        "sep" => 9,
        "oct" | "okt" => 10,
        "nov" => 11,
        "dec" | "dez" => 12,
        _ => return None,
    })
}

/// Whether a number is part of a longer one, such as a version or an address in a network.
/// `between` is what stands between its parts.
fn goes_on(mut beside: impl Iterator<Item = char>, between: Option<char>) -> bool {
    let c = beside.next();
    (c == Some('.') || c == between && matches!(c, Some('-' | '/')))
        && beside.next().is_some_and(|c| c.is_ascii_digit())
}

/// The dates in a text and where they stand, in that order. Those with only two digits for the year count if there are no
/// others: they are easily taken for something else.
fn dates_at(text: &str) -> Vec<(usize, NaiveDate)> {
    static RES: OnceLock<[Regex; 6]> = OnceLock::new();
    let [iso, numbers, day_first, month_first, short, short_name] = RES.get_or_init(|| {
        [
            r"\b(\d{4})([-/])(\d{2})([-/])(\d{2})\b",
            r"\b(\d{1,2})([-./])(\d{1,2})([-./])(\d{4})\b",
            r"(?i)\b(\d{1,2})(?:\.?\s+|[-/])(j[aä]n|feb|m[aä]r|apr|may|mai|jun|jul|aug|sep|o[ck]t|nov|de[cz])[a-zä]*(?:\.?,?\s+|[-/])(\d{4})\b",
            r"(?i)\b(jan|feb|mar|apr|may|jun|jul|aug|sep|oct|nov|dec)[a-z]*\.?\s+(\d{1,2})(?:st|nd|rd|th)?,?\s+(\d{4})\b",
            r"\b(\d{2})([-./])(\d{2})([-./])(\d{2})\b",
            r"(?i)\b(\d{1,2})(?:\s+|[-/])(j[aä]n|feb|m[aä]r|apr|may|mai|jun|jul|aug|sep|o[ck]t|nov|de[cz])[a-zä]*(?:\s+|[-/])(\d{2})\b",
        ]
        .map(|r| Regex::new(r).unwrap())
    });
    let latest = Utc::now().date_naive() + Duration::days(366);
    // where they stand, and what they say
    let look =
        |re: &Regex, read: &dyn Fn(&Captures) -> Option<NaiveDate>| -> Vec<(usize, NaiveDate)> {
            re.captures_iter(text)
                .filter_map(|c| {
                    let at = c.get(0)?;
                    let between = at.as_str().chars().find(|c| !c.is_ascii_digit());
                    if goes_on(text[..at.start()].chars().rev(), between)
                        || goes_on(text[at.end()..].chars(), between)
                    {
                        return None;
                    }
                    let d = read(&c).filter(|d| d.year() >= 1970 && *d <= latest)?;
                    Some((at.start(), d))
                })
                .collect()
        };
    let n = |c: &Captures, i: usize| c[i].parse::<u32>().unwrap_or(0);
    let day = |y: u32, m: u32, d: u32| NaiveDate::from_ymd_opt(y as i32, m, d);
    // the same between all parts; the day comes first, unless that cannot be
    let parts = |c: &Captures, y: u32| {
        let (a, b) = (n(c, 1), n(c, 3));
        let turned = b > 12 && a <= 12 && &c[2] != ".";
        let (d, m) = if turned { (b, a) } else { (a, b) };
        (c[2] == c[4]).then(|| day(y, m, d))?
    };
    let century = |y: u32| {
        let late = (2000 + y) as i32 > latest.year();
        if late { 1900 + y } else { 2000 + y }
    };
    let mut found = look(iso, &|c| {
        (c[2] == c[4]).then(|| day(n(c, 1), n(c, 3), n(c, 5)))?
    });
    found.extend(look(numbers, &|c| parts(c, n(c, 5))));
    found.extend(look(day_first, &|c| {
        day(n(c, 3), month_of(&c[2])?, n(c, 1))
    }));
    found.extend(look(month_first, &|c| {
        day(n(c, 3), month_of(&c[1])?, n(c, 2))
    }));
    if found.is_empty() {
        found = look(short, &|c| parts(c, century(n(c, 5))));
        found.extend(look(short_name, &|c| {
            day(century(n(c, 3)), month_of(&c[2])?, n(c, 1))
        }));
    }
    found.sort_by_key(|(at, _)| *at);
    found
}

/// What is written beside a date says what it is.
#[derive(Clone, Copy, PartialEq, PartialOrd, Debug)]
enum Said {
    /// Somebody was born then.
    Born,
    /// Something else happens then, such as a payment or a delivery.
    Other,
    Nothing,
    /// The date of the document.
    Date,
}

/// The words that say it: for a birthday, for something else, and for the date of the document.
fn labels() -> &'static [Regex; 3] {
    static RES: OnceLock<[Regex; 3]> = OnceLock::new();
    RES.get_or_init(|| {
        [
            r"\b(geb|geboren\w*|geb\.?[ -]?(dat|datum|tag|am)|geburts\w*|born|birth|birthday|birthdate|date of birth|dob|d\.o\.b|née|né)\b",
            r"\b(bis|until|till|due|fällig|fälligkeit|fälligkeitsdatum|zahlbar|zahlungsziel|gültig|valid|expires|expiry|ab|seit|since|zeitraum|period|lieferdatum|liefertermin|leistungsdatum|lieferung|delivery|delivered|termin|appointment|beginn|start|ende|end|kündigung|bestelldatum|ablaufdatum|bestellt|ordered|order|eintritt|vertrag vom|bescheid vom|schreiben vom|ihr schreiben|letter of)\b",
            r"\b(\w*datum|date|dated|ausgestellt|issued|invoice date|date of issue|kontoauszug vom|rechnung vom|befund vom|untersuchung vom|am|den)\b",
        ]
        .map(|r| Regex::new(&format!("(?i){r}")).unwrap())
    })
}

/// What the text before a date, or the head of its column, says about it.
fn said(before: &str) -> Said {
    // "Max Muster, * 24.12.1985", but not a point of a list; and an Austrian insurance number ends with the birthday
    static SIGN: OnceLock<Regex> = OnceLock::new();
    let sign = SIGN.get_or_init(|| {
        Regex::new(r"(?i)\w.*[*∗]\s*$|\b(sv-?nr|vsnr|vers\.?-?(nr|nummer)|(sozial)?versicherungs(nr|nummer))\W{0,3}\d{4}\W?$")
            .unwrap()
    });
    let [born, other, date] = labels();
    // the last word counts: "Datum" may be the head of the column beside it
    let last = |r: &Regex| r.find_iter(before).last().map(|m| m.end());
    let (o, d) = (last(other), last(date));
    if born.is_match(before) || sign.is_match(before) {
        Said::Born
    } else if o.is_some() && o >= d {
        Said::Other
    } else if d.is_some() {
        Said::Date
    } else {
        Said::Nothing
    }
}

/// Whether the words before a date are about a person: that is where a birthday stands, also without a word for it.
fn about_somebody(line: &str) -> bool {
    static RE: OnceLock<Regex> = OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"(?i)\b(patient(in|en)?|pat|versicherter?|kind|name|vorname|herrn?|frau|mr|mrs|ms|insured)\b")
            .unwrap()
    })
    .is_match(line)
}

/// A date in a text.
struct Found {
    day: NaiveDate,
    said: Said,
    /// The words for a birthday stand right before it.
    sure: bool,
    /// Beside a name.
    person: bool,
}

/// For each head of a column above a line, what it says about the dates below, if there is one for each.
fn heads(above: &str) -> Vec<Said> {
    let mut l: Vec<(usize, usize, Said)> = vec![];
    for (r, what) in labels().iter().zip([Said::Born, Said::Other, Said::Date]) {
        for m in r.find_iter(above) {
            // "date of birth" is not a date as well
            if !l
                .iter()
                .any(|(from, to, _)| m.start() < *to && *from < m.end())
            {
                l.push((m.start(), m.end(), what));
            }
        }
    }
    l.sort_by_key(|(from, _, _)| *from);
    l.into_iter().map(|(_, _, what)| what).collect()
}

fn found(text: &str) -> Vec<Found> {
    let all = dates_at(text);
    let mut out: Vec<Found> = vec![];
    // where the date before ends, and its line begins
    let mut end = 0;
    for (k, (at, day)) in all.iter().enumerate() {
        let (at, day) = (*at, *day);
        // what is said on the same line, or on the one above if the date has its own, and not about the date before
        // two of them may stand together: "01.02.2024-29.02.2024"
        let mut lines = text.get(end..at).unwrap_or("").rsplit('\n');
        let same = lines.next().unwrap_or("").trim();
        let before = if same.is_empty() {
            lines.next().unwrap_or("")
        } else {
            same
        };
        let from = before.char_indices().rev().nth(39).map_or(0, |(i, _)| i);
        let mut what = said(&before[from..]);
        let next = text[at..].find('\n').map_or(text.len(), |n| at + n);
        let start = text[..at].rfind('\n').map_or(0, |n| n + 1);
        // a table: the line above says what is in which column
        let near = labels()[0].find_iter(before).last();
        let sure = !same.is_empty() && near.is_some_and(|m| before.len() - m.end() <= 12);
        if (what == Said::Nothing || same.is_empty()) && start > 0 {
            let above = text[..start - 1]
                .trim_end()
                .rsplit('\n')
                .next()
                .unwrap_or("");
            let here = |(a, _): &&(usize, NaiveDate)| (start..next).contains(a);
            let first = all[..k].iter().rev().take_while(here).count();
            let n = first + all[k..].iter().take_while(here).count();
            let heads = heads(above);
            // one that has a date of its own is about that
            let own = all[..k]
                .iter()
                .any(|(a, _)| (start - 1 - above.len()..start).contains(a));
            if heads.len() == n && !own && (n > 1 || what == Said::Nothing) {
                what = heads[first];
            }
        }
        end = at + text[at..].find(char::is_whitespace).unwrap_or(0);
        // "24.12.1985 geboren in Linz", "24.12.1985 (geb.)"
        let after: String = text[at..next].split_whitespace().skip(1).take(1).collect();
        if what != Said::Other
            && after.trim_start_matches('(').starts_with("geb")
            && !after.starts_with("gebu")
        {
            what = Said::Born;
            // nor is that about the next one
            end = at + text[at..].find("geb").map_or(0, |n| n + 3);
        }
        out.push(Found {
            day,
            said: what,
            sure,
            person: about_somebody(&text[start..at]),
        });
    }
    // said once it counts for the others, too: page two only repeats the name and the birthday
    let born: HashSet<NaiveDate> = (out.iter())
        .filter(|f| f.said == Said::Born)
        .map(|f| f.day)
        .collect();
    for f in out.iter_mut().filter(|f| f.said != Said::Date) {
        if born.contains(&f.day) {
            f.said = Said::Born;
        }
    }
    // no word says so, but it is long before all the others, or beside a name and at least a year before
    let newest = out.iter().map(|f| f.day).max();
    let today = Utc::now().date_naive();
    for f in out.iter_mut().filter(|f| f.said == Said::Nothing) {
        let years = |n: i64| f.day + Duration::days(366 * n);
        let alone = newest == Some(f.day);
        if newest.is_some_and(|n| n > years(10) || f.person && n > years(1))
            || f.person && alone && today > years(1)
        {
            f.said = Said::Born;
        }
    }
    out
}

/// The dates in a text, as they stand there, without birthdays.
pub fn offered(text: &str) -> Vec<NaiveDate> {
    let mut l = found(text);
    l.retain(|f| f.said != Said::Born);
    l.into_iter().map(|f| f.day).collect()
}

/// The date of a document from its text: the first that is called so, or else the first one there, and what is said about it.
/// Not one that is still to come, as those are when something is due, and not a birthday, or one of `not`.
fn best(found: &[Found], not: &[NaiveDate]) -> Option<(Said, NaiveDate)> {
    // the server's clock says UTC, and in the east tomorrow has begun
    let tomorrow = Utc::now().date_naive() + Duration::days(1);
    let mut best: Option<(Said, NaiveDate)> = None;
    for f in found {
        if f.day <= tomorrow
            && f.said != Said::Born
            && !not.contains(&f.day)
            && best.is_none_or(|(b, _)| f.said > b)
        {
            best = Some((f.said, f.day));
        }
    }
    best
}

/// The same as `best`, and it also asks the archive about old dates nothing is said about: if another document calls it a
/// birthday, or several newer ones have it, too, it is not the date of this one.
pub async fn of_document(pool: &crate::sql::Pool, text: &str) -> Result<Option<NaiveDate>> {
    let found = found(text);
    let mut not = vec![];
    while let Some((said, day)) = best(&found, &not) {
        let old = day < Utc::now().date_naive() - Duration::days(366);
        if said != Said::Nothing || !old || !comes_back(pool, text, day, true).await? {
            return Ok(Some(day));
        }
        not.push(day);
    }
    Ok(None)
}

/// Whether another document calls this day a birthday, or, with `often`, several newer ones have it.
async fn comes_back(
    pool: &crate::sql::Pool,
    text: &str,
    day: NaiveDate,
    often: bool,
) -> Result<bool> {
    // as they are mostly written
    let forms = [
        "%d.%m.%Y",
        "%-d.%-m.%Y",
        "%d/%m/%Y",
        "%d-%m-%Y",
        "%Y-%m-%d",
        "%d.%m.%y",
    ];
    let any = forms.map(|_| "instr(content, ?) > 0").join(" OR ");
    let mut q = crate::sql::scalar::<String>(format!(
        "SELECT content FROM documents WHERE deleted_at IS NULL AND ({any}) ORDER BY id DESC LIMIT 50"
    ));
    for f in forms {
        q = q.bind(day.format(f).to_string());
    }
    let others = q.fetch_all(pool).await?;
    let text = text.to_string();
    Ok(tokio::task::spawn_blocking(move || {
        let mut newer = 0;
        for o in others.iter().filter(|o| **o != text) {
            let found = found(o);
            // only one that cannot be mistaken: it counts for the whole archive
            if found.iter().any(|f| f.day == day && f.sure) {
                return true;
            }
            newer += usize::from(found.iter().any(|f| f.day > day + Duration::days(366)));
        }
        often && newer >= 3
    })
    .await?)
}

/// Whether this day is a birthday in a text, as far as that or the archive says so.
pub async fn is_birthday(pool: &crate::sql::Pool, text: &str, day: NaiveDate) -> Result<bool> {
    let mut said = None;
    for f in found(text).iter().filter(|f| f.day == day) {
        if said.is_none_or(|s| f.said > s) {
            said = Some(f.said);
        }
    }
    Ok(match said {
        Some(Said::Born) => true,
        Some(Said::Nothing) => comes_back(pool, text, day, false).await?,
        _ => false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn find_dates(text: &str) -> Vec<NaiveDate> {
        dates_at(text).into_iter().map(|(_, d)| d).collect()
    }
    fn date_of(text: &str) -> Option<NaiveDate> {
        best(&found(text), &[]).map(|(_, d)| d)
    }

    #[test]
    fn dates() {
        let d =
            find_dates("Invoice date 15.03.2024, due 2024-04-01 and March 20, 2024; 31 Dez 2023");
        let s: Vec<String> = d.iter().map(|x| x.to_string()).collect();
        assert!(
            s.contains(&"2024-03-15".into())
                && s.contains(&"2024-04-01".into())
                && s.contains(&"2024-03-20".into())
                && s.contains(&"2023-12-31".into()),
            "{s:?}"
        );
        assert!(find_dates("on 99.99.2024 and 01.01.1900").is_empty());
        let dates =
            |t: &str| -> Vec<String> { find_dates(t).iter().map(|d| d.to_string()).collect() };
        assert_eq!(dates("Wien, am 3. März 2024"), ["2024-03-03"]);
        assert_eq!(
            dates("5. Jänner 2025, 28. Feber 2025, 1. Mai 2025, 31. JÄNNER 2024"),
            ["2025-01-05", "2025-02-28", "2025-05-01", "2024-01-31"]
        );
        // two digits for the year: only where there is nothing better, and not as a part of another number
        assert_eq!(dates("Datum 07.03.25, Seite 1"), ["2025-03-07"]);
        assert_eq!(dates("geboren 24.12.85"), ["1985-12-24"]);
        assert_eq!(dates("07.03.25 und 09.03.2025"), ["2025-03-09"]);
        // as on receipts
        assert_eq!(dates("DATE 23-06-2018 12:01"), ["2018-06-23"]);
        assert_eq!(dates("15-07-18 / 03/04/18"), ["2018-07-15", "2018-04-03"]);
        assert_eq!(
            dates("05-JAN-2017, 14/JUN/2017"),
            ["2017-01-05", "2017-06-14"]
        );
        assert_eq!(dates("15 JUN 18"), ["2018-06-15"]);
        assert_eq!(
            dates("2016/05/01, 12/31/2016"),
            ["2016-05-01", "2016-12-31"]
        );
        assert!(dates("Tel 03-12-11-10, 1/2-2018, 11-22-33-44, 34-56-78").is_empty());
        assert_eq!(dates("01.02.2024-05.02.2024").len(), 2);
        assert!(dates("Router 10.11.12.13, Version 2.10.11.12, Tel. 01.02.03.04.05").is_empty());
    }
    #[test]
    fn a_document_is_not_from_the_future() {
        let day =
            |n: i64| (chrono::Utc::now().date_naive() + chrono::Duration::days(n)).to_string();
        let text = format!("zahlbar bis {}, Rechnung vom {}", day(14), day(-2));
        assert_eq!(date_of(&text).map(|d| d.to_string()), Some(day(-2)));
        assert_eq!(date_of(&format!("zahlbar bis {}", day(14))), None);
        // it is still offered, for a field that says when something is due
        assert_eq!(find_dates(&text).len(), 2);
        for (text, date) in [
            (
                "Kunde geb. 24.12.1985\nWien, am 3. März 2024",
                Some("2024-03-03"),
            ),
            ("Patient, born 1985-12-24", None),
            (
                "Bestellt 01.02.2024\nRechnungsdatum: 05.02.2024",
                Some("2024-02-05"),
            ),
            (
                "Zeitraum 01.01.2024 - 31.01.2024\nDatum\n02.02.2024",
                Some("2024-02-02"),
            ),
            (
                "Ihr Schreiben vom 01.02.2024\nLinz, 09.02.2024",
                Some("2024-02-09"),
            ),
            (
                "Datum 01.02.2024 zahlbar bis 15.02.2024",
                Some("2024-02-01"),
            ),
            ("fällig 15.02.2024", Some("2024-02-15")),
            (
                "Zeitraum 01.02.2024-29.02.2024 Rechnung vom 05.03.2024",
                Some("2024-03-05"),
            ),
            (
                "03.02.2024 (geb)ü 04.02.2024/05.02.2024ü",
                Some("2024-02-04"),
            ),
            ("Zahl 7\n03.02.2024\n04.02.2024", Some("2024-02-03")),
        ] {
            assert_eq!(
                date_of(text).map(|d| d.to_string()).as_deref(),
                date,
                "{text}"
            );
        }
    }

    /// As they are on the papers of doctors, hospitals and laboratories.
    #[test]
    fn a_birthday_is_not_the_date() {
        for text in [
            "Pat.: Max Muster, geb. 24.12.1985\nBefund vom 05.02.2024",
            "Max Muster *24.12.1985\nLinz, 05.02.2024",
            "Max Muster, * 24.12.1985\nLinz, 05.02.2024",
            "Geb.Dat.: 24.12.1985\n05.02.2024",
            "Geb.-Datum 24.12.1985 weiblich\n05.02.2024",
            "GebDat: 24.12.1985\n05.02.2024",
            "GEBURTSDATUM\n24.12.1985\nOrdination 05.02.2024",
            "Name Geburtsdatum SVNR\nMuster Max 24.12.1985 1234\n05.02.2024",
            "Name: Geburtsdatum: Aufnahme am:\nMuster Max 24.12.1985 05.02.2024",
            "Aufnahmedatum Geburtsdatum\n05.02.2024 24.12.1985",
            "SVNR 1234 24.12.85\nWien, 05.02.24",
            "VSNR: 1234/24.12.85\nWien, 05.02.24",
            "Date of birth: 24/12/1985\n05/02/2024",
            "DOB 12/24/1985 Visit 05/02/2024",
            "D.O.B.: 24 Dec 1985\n5 Feb 2024",
            "Max Muster, am 24.12.1985 geboren, war am 05.02.2024 bei uns",
            // no word for it
            "Max Muster 24.12.1985\nDiagnose: Schnupfen\n05.02.2024",
            "Patient: Lisa Muster 24.12.2021\nKinderarzt, 05.02.2024",
            "Herrn Max Muster, 24.12.1985\nTermin: 05.02.2024",
            // page two only repeats it
            "Muster 24.12.1985 Seite 2\ngeb. 24.12.1985\n05.02.2024",
        ] {
            assert_eq!(
                date_of(text).map(|d| d.to_string()).as_deref(),
                Some("2024-02-05"),
                "{text}"
            );
            assert!(!offered(text).iter().any(|d| d.month() == 12), "{text}");
        }
        for text in [
            "Patient: Max Muster, 24.12.1985",
            "Versicherter Muster 24.12.1985\nRezept",
        ] {
            assert_eq!(date_of(text), None, "{text}");
        }
        // and what is not one
        for (text, day) in [
            ("Linz, 24.12.1985\nSehr geehrter Herr Muster", "1985-12-24"),
            ("Frau Muster, Datum: 05.02.2024", "2024-02-05"),
            ("Gebühr 05.02.2024", "2024-02-05"),
            ("* 05.02.2024 Eintritt\n* 06.02.2024 Austritt", "2024-02-05"),
            ("Name Datum Betrag\nMuster 05.02.2024 12,00", "2024-02-05"),
            ("Urkunde vom 01.03.2015\nNachtrag 05.02.2020", "2015-03-01"),
        ] {
            assert_eq!(
                date_of(text).map(|d| d.to_string()).as_deref(),
                Some(day),
                "{text}"
            );
        }
    }

    #[tokio::test]
    async fn the_archive_knows_birthdays() {
        let dir = std::env::temp_dir().join(format!("wp-born-{}", uuid::Uuid::new_v4()));
        let pool = crate::db::connect(&dir.join("w.db")).await.unwrap();
        let add = async |t: &str| {
            crate::sql::query("INSERT INTO documents (content, mime_type, checksum, created, modified, added) VALUES (?, 'text/plain', ?, '2025-01-01', '2025-01-01', '2025-01-01')")
                .bind(t).bind(t).execute(&pool).await.unwrap();
        };
        let of = async |t: &str| of_document(&pool, t).await.unwrap().map(|d| d.to_string());
        let note = "Muster 24.12.1985 Schnupfen\nTee trinken";
        assert_eq!(
            of(note).await.as_deref(),
            Some("1985-12-24"),
            "nobody knows"
        );
        add("Max Muster, geb. am 24.12.1985\nWien, 05.02.2024").await;
        assert_eq!(of(note).await, None);
        // one that is in many newer ones without a word, such as when a contract was made
        let bill = |n: i32| format!("Polizze 1.3.2015\nPraemie 0{n}.02.2018");
        let old = "Polizze 1.3.2015";
        for n in 1..=3 {
            assert_eq!(of(old).await.as_deref(), Some("2015-03-01"), "{n}");
            add(&bill(n)).await;
        }
        assert_eq!(of(old).await, None);
        assert_eq!(of("Datum: 1.3.2015").await.as_deref(), Some("2015-03-01"));
        let _ = std::fs::remove_dir_all(dir);
    }
}
