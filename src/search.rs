//! Full-text index on SQLite FTS5. The index row shares the document id as rowid and is
//! updated by the same code paths that change the document.

use crate::api::util::{IN_IDS, id_list};
use crate::sql::{Conn, Pool};

/// Documents indexed in one transaction: many are much faster together, but nothing else can write meanwhile.
const TOGETHER: usize = 250;

pub async fn reindex_document(pool: &Pool, id: i64) -> anyhow::Result<()> {
    reindex(pool, &[id]).await
}

/// Index these documents anew. Those in the trash or gone lose their entry.
pub async fn reindex(pool: &Pool, ids: &[i64]) -> anyhow::Result<()> {
    for some in ids.chunks(TOGETHER) {
        let mut tx = pool.begin().await?;
        reindex_tx(&mut tx, some).await?;
        tx.commit().await?;
    }
    Ok(())
}

pub async fn reindex_tx(tx: &mut Conn, ids: &[i64]) -> anyhow::Result<()> {
    let list = id_list(ids);
    crate::sql::query(format!("DELETE FROM documents_fts WHERE rowid {IN_IDS}"))
        .bind(&list)
        .execute(&mut *tx)
        .await?;
    // of a field with choices the document has the id of one; people search for its label
    crate::sql::query(format!(
        "INSERT INTO documents_fts (rowid, title, content, correspondent, document_type, tags, notes, custom_fields)
         SELECT d.id, d.title, with_split_words(d.content), coalesce(c.name, ''), coalesce(t.name, ''),
           coalesce((SELECT group_concat(g.name, ' ') FROM document_tags dt JOIN tags g ON g.id = dt.tag_id WHERE dt.document_id = d.id), ''),
           coalesce((SELECT group_concat(n.note, ' ') FROM notes n WHERE n.document_id = d.id), ''),
           coalesce((SELECT group_concat(CASE
               WHEN NOT json_valid(i.value) THEN i.value
               WHEN f.data_type = 'select' AND json_valid(f.extra_data) THEN (SELECT json_extract(o.value, '$.label') FROM json_each(f.extra_data, '$.select_options') o
                 WHERE json_extract(o.value, '$.id') = json_extract(i.value, '$'))
               ELSE json_extract(i.value, '$') END, ' ')
             FROM custom_field_instances i JOIN custom_fields f ON f.id = i.field_id WHERE i.document_id = d.id), '')
         FROM documents d
         LEFT JOIN correspondents c ON c.id = d.correspondent_id
         LEFT JOIN document_types t ON t.id = d.document_type_id
         WHERE d.id {IN_IDS} AND d.deleted_at IS NULL"
    ))
    .bind(&list)
    .execute(&mut *tx)
    .await?;
    Ok(())
}

pub async fn rebuild_all(pool: &Pool) -> anyhow::Result<usize> {
    crate::sql::query("DELETE FROM documents_fts")
        .execute(pool)
        .await?;
    let ids: Vec<i64> = crate::sql::scalar("SELECT id FROM documents WHERE deleted_at IS NULL")
        .fetch_all(pool)
        .await?;
    reindex(pool, &ids).await?;
    // many small parts become few large ones, which are searched faster
    crate::sql::query("INSERT INTO documents_fts (documents_fts) VALUES ('optimize')")
        .execute(pool)
        .await?;
    Ok(ids.len())
}

/// A text for the index: words that are split at the end of a line are there as a whole, too, at the end.
pub fn with_split_words(text: &str) -> std::borrow::Cow<'_, str> {
    let mut whole = vec![];
    let mut lines = text.lines().peekable();
    while let (Some(line), Some(next)) = (lines.next(), lines.peek()) {
        let Some(start) = line
            .trim_end()
            .strip_suffix(['-', '\u{2010}', '\u{AD}', '¬'])
        else {
            continue;
        };
        let begins = start.rfind(|c: char| !c.is_alphabetic());
        let begins = begins.map_or(0, |i| {
            i + start[i..].chars().next().map_or(0, char::len_utf8)
        });
        let first = &start[begins..];
        let next = next.trim_start();
        let second = &next[..next
            .find(|c: char| !c.is_alphabetic())
            .unwrap_or(next.len())];
        // "Müller-/Lüdenscheidt" are two words
        if first.chars().count() >= 2 && second.starts_with(char::is_lowercase) {
            whole.push(format!("{first}{second}"));
        }
    }
    match whole.is_empty() {
        true => text.into(),
        false => format!("{text}\n{}", whole.join(" ")).into(),
    }
}

/// Up to version 0.11.1 words split at the end of a line were in the index as two. Indexes those documents again.
pub async fn index_split_words(pool: &Pool) -> anyhow::Result<()> {
    let ids: Vec<i64> = crate::sql::scalar(
        "SELECT id FROM documents WHERE deleted_at IS NULL AND length(with_split_words(content)) != length(content)",
    )
    .fetch_all(pool)
    .await?;
    reindex(pool, &ids).await
}

/// The words of a plain text, each as a term for the index.
pub fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split_whitespace().map(loose)
}

fn quote(term: &str) -> String {
    // SQLite takes a text to end at the character 0
    format!("\"{}\"", term.replace('\0', " ").replace('"', "\"\""))
}

/// The ways to write a term: "Strasse" is also meant to find "Straße", and the other way round. The index takes away the
/// marks of all other letters by itself.
fn spellings(term: &str) -> Vec<String> {
    let small = term.to_lowercase();
    let mut all = vec![quote(term)];
    if small.contains('ß') {
        all.push(quote(&small.replace('ß', "ss")));
    }
    if small.contains("ss") {
        all.push(quote(&small.replace("ss", "ß")));
    }
    all
}

fn any(mut terms: Vec<String>) -> String {
    match terms.len() {
        1 => terms.remove(0),
        _ => format!("({})", terms.join(" OR ")),
    }
}

/// Exactly this term.
fn exact(term: &str) -> String {
    any(spellings(term))
}

/// Everything that begins with it.
fn beginning(term: &str) -> String {
    any(spellings(term).iter().map(|t| format!("{t}*")).collect())
}

/// A word the way people search for it: "Rechnung" is also meant to find "Rechnungen" and "Rechnungsnummer". Where the very
/// word is found the document counts for more. Numbers and very short words are meant as they are.
fn loose(term: &str) -> String {
    if term.chars().count() < 3 || !term.chars().all(char::is_alphabetic) {
        return exact(term);
    }
    let mut all = spellings(term);
    all.extend(spellings(term).iter().map(|t| format!("{t}*")));
    any(all)
}

/// What a query looks for, as FTS5 MATCH expressions.
#[derive(Debug, PartialEq)]
pub enum Search {
    /// The documents that match.
    For(String),
    /// All but those that match: FTS5 itself can only take away from something found.
    Without(String),
}

/// The condition on documents `d` for `Search::Without`, with the expression to be bound.
pub const WITHOUT: &str =
    "d.id NOT IN (SELECT rowid FROM documents_fts WHERE documents_fts MATCH ?)";

/// Translate a user query (phrases, AND/OR/NOT, `prefix*`, `field:term`) into an FTS5 MATCH expression. Phrases in quotes
/// are looked for as they are, and NOT leaves out no more than what was written.
/// Every term is quoted, so user input can never inject FTS syntax.
pub fn to_fts_query(q: &str) -> Option<Search> {
    let mut parts: Vec<String> = vec![];
    // what comes after a NOT with nothing before it to take it away from
    let mut left_out: Vec<String> = vec![];
    let chars: Vec<char> = q.chars().collect();
    let mut i = 0;
    let mut pending_op: Option<&str> = None;
    while i < chars.len() {
        if chars[i].is_whitespace() {
            i += 1;
            continue;
        }
        let mut field: Option<&str> = None;
        // field prefix
        let start = i;
        let mut j = i;
        while j < chars.len() && (chars[j].is_alphanumeric() || chars[j] == '_') {
            j += 1;
        }
        if j < chars.len() && chars[j] == ':' && j > start {
            let name: String = chars[start..j].iter().collect();
            field = match name.to_lowercase().as_str() {
                "title" => Some("title"),
                "content" => Some("content"),
                "correspondent" => Some("correspondent"),
                "type" | "document_type" => Some("document_type"),
                "tag" | "tags" => Some("tags"),
                "note" | "notes" => Some("notes"),
                "custom_fields" => Some("custom_fields"),
                _ => None,
            };
            if field.is_some() {
                i = j + 1;
            }
        }
        let (term, phrase) = if i < chars.len() && chars[i] == '"' {
            let mut k = i + 1;
            while k < chars.len() && chars[k] != '"' {
                k += 1;
            }
            let t: String = chars[i + 1..k.min(chars.len())].iter().collect();
            i = (k + 1).min(chars.len());
            (t, true)
        } else {
            let mut k = i;
            while k < chars.len() && !chars[k].is_whitespace() {
                k += 1;
            }
            let t: String = chars[i..k].iter().collect();
            i = k;
            (t, false)
        };
        if !phrase {
            match term.as_str() {
                "AND" => {
                    pending_op = Some("AND");
                    continue;
                }
                "OR" => {
                    pending_op = Some("OR");
                    continue;
                }
                "NOT" => {
                    pending_op = Some("NOT");
                    continue;
                }
                _ => {}
            }
        }
        let (core, prefix) = if !phrase && term.ends_with('*') {
            (term.trim_end_matches('*').to_string(), true)
        } else {
            (term, false)
        };
        let core: String = core.chars().filter(|c| *c != '(' && *c != ')').collect();
        if core.trim().is_empty() {
            continue;
        }
        let core = core.trim();
        let mut expr = match pending_op {
            _ if prefix => beginning(core),
            Some("NOT") => exact(core),
            _ if phrase => exact(core),
            _ => loose(core),
        };
        if let Some(f) = field {
            expr = format!("{f} : {expr}");
        }
        match pending_op.take() {
            Some("NOT") if parts.is_empty() => left_out.push(expr),
            Some("NOT") => parts.push(format!("NOT {expr}")),
            Some("OR") if !parts.is_empty() => {
                parts.push(format!("OR {expr}"));
            }
            _ => {
                if !parts.is_empty() {
                    parts.push(format!("AND {expr}"));
                } else {
                    parts.push(expr);
                    parts.extend(left_out.drain(..).map(|e| format!("NOT {e}")));
                }
            }
        }
    }
    if !parts.is_empty() {
        return Some(Search::For(parts.join(" ")));
    }
    (!left_out.is_empty()).then(|| Search::Without(left_out.join(" OR ")))
}

pub async fn autocomplete(
    pool: &crate::sql::Pool,
    u: &crate::auth::AuthUser,
    term: &str,
    limit: i64,
) -> anyhow::Result<Vec<String>> {
    let t: String = term
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric())
        .collect();
    if t.is_empty() {
        return Ok(vec![]);
    }
    // range seek on the (sorted) vocabulary, then rank only that small candidate set by document frequency
    let upper = format!("{t}\u{10FFFF}");
    // the vocabulary is that of all documents: a word is suggested only if a document the user may see has it
    let seen = if u.is_superuser {
        String::new()
    } else {
        format!(
            " AND EXISTS (SELECT 1 FROM documents_fts JOIN documents d ON d.id = documents_fts.rowid WHERE documents_fts MATCH '\"' || v.term || '\"' AND {})",
            u.visible("document", "d")
        )
    };
    crate::sql::scalar(format!(
        "SELECT term FROM (SELECT term, doc FROM documents_vocab WHERE term >= ?1 AND term < ?2 LIMIT 300) v WHERE length(term) > 2{seen} ORDER BY doc DESC, term LIMIT ?3"
    ))
    .bind(&t)
    .bind(upper)
    .bind(limit.clamp(1, 100))
    .fetch_all(pool)
    .await
}

/// Key terms of a document for "more like this" (most frequent non-trivial words).
pub async fn more_like_terms(pool: &crate::sql::Pool, id: i64) -> anyhow::Result<Option<String>> {
    let Some(content) =
        crate::sql::scalar::<String>("SELECT title || ' ' || content FROM documents WHERE id = ?")
            .bind(id)
            .fetch_optional(pool)
            .await?
    else {
        return Ok(None);
    };
    let mut freq: std::collections::HashMap<String, usize> = Default::default();
    for w in content
        .split(|c: char| !c.is_alphanumeric())
        .map(|w| w.to_lowercase())
        .filter(|w| w.chars().count() > 4)
    {
        *freq.entry(w).or_default() += 1;
    }
    let mut v: Vec<_> = freq.into_iter().collect();
    v.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
    let terms: Vec<String> = v.into_iter().take(12).map(|(w, _)| quote(&w)).collect();
    Ok((!terms.is_empty()).then(|| terms.join(" OR ")))
}

#[cfg(test)]
mod tests {
    use super::{Search, to_fts_query, with_split_words};

    #[test]
    fn words_split_at_the_end_of_a_line_are_whole_in_the_index() {
        let text = "Die Rech-\nnung über die (Haus-  \n  verwaltung), Müller-\nLüdenscheidt, 2024-\nneu, a-\nb Ende-";
        let whole = with_split_words(text);
        assert_eq!(whole, format!("{text}\nRechnung Hausverwaltung"));
        assert_eq!(
            with_split_words("über‐\nmäßig").lines().last(),
            Some("übermäßig")
        );
        assert_eq!(with_split_words("no\nsplit - words"), "no\nsplit - words");
        assert_eq!(with_split_words(""), "");
    }

    #[test]
    fn query_translation() {
        let to_fts_query = |q: &str| match super::to_fts_query(q) {
            Some(Search::For(e)) => Some(e),
            Some(Search::Without(e)) => panic!("only leaves out {e}"),
            None => None,
        };
        assert_eq!(
            to_fts_query("foo bar").unwrap(),
            "(\"foo\" OR \"foo\"*) AND (\"bar\" OR \"bar\"*)"
        );
        assert_eq!(
            to_fts_query("\"exact phrase\" OR inv*").unwrap(),
            "\"exact phrase\" OR \"inv\"*"
        );
        assert_eq!(
            to_fts_query("title:2025 NOT draft").unwrap(),
            "title : \"2025\" NOT \"draft\""
        );
        assert_eq!(
            to_fts_query("title:straße* Fuss").unwrap(),
            "title : (\"straße\"* OR \"strasse\"*) AND (\"Fuss\" OR \"fuß\" OR \"Fuss\"* OR \"fuß\"*)"
        );
        // user input can never inject FTS syntax
        assert_eq!(to_fts_query("a\" OR \"b").unwrap(), "\"a\"\"\" OR \"b\"");
        assert!(to_fts_query("   ").is_none());
        assert_eq!(to_fts_query("1\u{0}2").unwrap(), "\"1 2\"");
        // what is left out may come first
        assert_eq!(
            to_fts_query("NOT car NOT title:bus inv* 25").unwrap(),
            "\"inv\"* NOT \"car\" NOT title : \"bus\" AND \"25\""
        );
    }

    #[test]
    fn a_query_can_only_leave_out() {
        let without = |e: &str| Some(Search::Without(e.into()));
        assert_eq!(to_fts_query("NOT car"), without("\"car\""));
        assert_eq!(
            to_fts_query("NOT car NOT \"a b\""),
            without("\"car\" OR \"a b\"")
        );
        assert_eq!(to_fts_query("NOT"), None);
    }
}

/// A `created:[-1 week to now]` style range pulled out of a user query.
#[derive(Debug, PartialEq)]
pub struct DateRange {
    pub field: &'static str, // "created" | "added" | "modified"
    pub from: Option<chrono::NaiveDate>,
    pub to: Option<chrono::NaiveDate>,
}

fn parse_bound(s: &str, today: chrono::NaiveDate) -> Option<Option<chrono::NaiveDate>> {
    let s = s.trim();
    if s == "*" {
        return Some(None);
    }
    if s == "now" || s == "today" {
        return Some(Some(today));
    }
    if let Some(rel) = s.strip_prefix('-') {
        let mut it = rel.split_whitespace();
        let n: u32 = it.next()?.parse().ok()?;
        let unit = it.next()?.trim_end_matches('s');
        let d = match unit {
            "day" => today.checked_sub_days(chrono::Days::new(n as u64))?,
            "week" => today.checked_sub_days(chrono::Days::new(n as u64 * 7))?,
            "month" => today.checked_sub_months(chrono::Months::new(n))?,
            "year" => today.checked_sub_months(chrono::Months::new(n.checked_mul(12)?))?,
            _ => return None,
        };
        return Some(Some(d));
    }
    chrono::NaiveDate::parse_from_str(s.get(..10)?, "%Y-%m-%d")
        .ok()
        .map(Some)
}

/// Remove `created|added|modified:[A to B]` clauses (also `field:today`/`yesterday`) from a query and
/// return them as date ranges; the remainder is a plain text query.
pub fn extract_date_ranges(q: &str, today: chrono::NaiveDate) -> (String, Vec<DateRange>) {
    use regex::Regex;
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    let re = RE.get_or_init(|| Regex::new(r"(?i)\b(created|added|modified):(?:\[\s*([^\]]*?)\s+to\s+([^\]]*?)\s*\]|(today|yesterday|\d{4}-\d{2}-\d{2}))").unwrap());
    let mut ranges = vec![];
    let rest = re.replace_all(q, |c: &regex::Captures| {
        let field = match c[1].to_lowercase().as_str() {
            "created" => "created",
            "added" => "added",
            _ => "modified",
        };
        let range = if let Some(single) = c.get(4) {
            let d = match single.as_str().to_lowercase().as_str() {
                "today" => Some(today),
                "yesterday" => today.pred_opt(),
                iso => chrono::NaiveDate::parse_from_str(iso, "%Y-%m-%d").ok(),
            };
            d.map(|d| DateRange {
                field,
                from: Some(d),
                to: Some(d),
            })
        } else {
            match (parse_bound(&c[2], today), parse_bound(&c[3], today)) {
                (Some(from), Some(to)) => Some(DateRange { field, from, to }),
                _ => None,
            }
        };
        match range {
            Some(r) => {
                ranges.push(r);
                String::new()
            }
            None => c[0].to_string(),
        }
    });
    (rest.trim().to_string(), ranges)
}

#[cfg(test)]
mod range_tests {
    use super::*;
    #[test]
    fn date_ranges_are_extracted() {
        let today = chrono::NaiveDate::from_ymd_opt(2026, 12, 14).unwrap();
        let (rest, r) = extract_date_ranges("invoice created:[-1 week to now] acme", today);
        assert_eq!(rest, "invoice  acme");
        assert_eq!(
            r,
            vec![DateRange {
                field: "created",
                from: chrono::NaiveDate::from_ymd_opt(2026, 12, 7),
                to: Some(today)
            }]
        );
        let (_, r) = extract_date_ranges("added:[2020-01-01 to *]", today);
        assert_eq!(r[0].to, None);
        let (rest, r) = extract_date_ranges("modified:yesterday", today);
        assert!(rest.is_empty() && r[0].from == today.pred_opt());
        // unparsable ranges stay in the text query instead of silently matching everything
        let (rest, r) = extract_date_ranges("created:[foo to bar]", today);
        assert!(r.is_empty() && rest.contains("created"));
        let (_, r) = extract_date_ranges("created:[-400000000 year to now]", today);
        assert!(r.is_empty());
    }
}
