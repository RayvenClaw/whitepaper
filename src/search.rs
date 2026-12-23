//! Full-text index on SQLite FTS5. The index row shares the document id as rowid and is
//! updated by the same code paths that change the document.

pub async fn reindex_document(pool: &crate::sql::Pool, id: i64) -> anyhow::Result<()> {
    let mut tx = pool.begin().await?;
    reindex_tx(&mut tx, id).await?;
    tx.commit().await?;
    Ok(())
}

pub async fn reindex_tx(tx: &mut crate::sql::Conn, id: i64) -> anyhow::Result<()> {
    crate::sql::query("DELETE FROM documents_fts WHERE rowid = ?")
        .bind(id)
        .execute(&mut *tx)
        .await?;
    let Some(r) = crate::sql::query(
        "SELECT d.title, d.content, c.name AS corr, t.name AS dtype FROM documents d
         LEFT JOIN correspondents c ON c.id = d.correspondent_id
         LEFT JOIN document_types t ON t.id = d.document_type_id
         WHERE d.id = ? AND d.deleted_at IS NULL",
    )
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?
    else {
        return Ok(());
    };
    let tags: Vec<String> = crate::sql::scalar("SELECT t.name FROM document_tags dt JOIN tags t ON t.id = dt.tag_id WHERE dt.document_id = ?")
        .bind(id).fetch_all(&mut *tx).await?;
    let notes: Vec<String> = crate::sql::scalar("SELECT note FROM notes WHERE document_id = ?")
        .bind(id)
        .fetch_all(&mut *tx)
        .await?;
    let cfs: Vec<String> = crate::sql::scalar(
        "SELECT coalesce(value,'') FROM custom_field_instances WHERE document_id = ?",
    )
    .bind(id)
    .fetch_all(&mut *tx)
    .await?;
    crate::sql::query("INSERT INTO documents_fts (rowid, title, content, correspondent, document_type, tags, notes, custom_fields) VALUES (?,?,?,?,?,?,?,?)")
        .bind(id)
        .bind(r.get::<String, _>("title"))
        .bind(r.get::<String, _>("content"))
        .bind(r.get::<Option<String>, _>("corr").unwrap_or_default())
        .bind(r.get::<Option<String>, _>("dtype").unwrap_or_default())
        .bind(tags.join(" "))
        .bind(notes.join(" "))
        .bind(cfs.join(" "))
        .execute(&mut *tx).await?;
    Ok(())
}

/// After an entity (tag/correspondent/type) was renamed, refresh dependent documents.
pub async fn reindex_all_for_entity(
    pool: &crate::sql::Pool,
    table: &str,
    id: i64,
) -> anyhow::Result<()> {
    let ids: Vec<i64> = match table {
        "tags" => {
            crate::sql::scalar("SELECT document_id FROM document_tags WHERE tag_id = ?")
                .bind(id)
                .fetch_all(pool)
                .await?
        }
        "correspondents" => {
            crate::sql::scalar("SELECT id FROM documents WHERE correspondent_id = ?")
                .bind(id)
                .fetch_all(pool)
                .await?
        }
        "document_types" => {
            crate::sql::scalar("SELECT id FROM documents WHERE document_type_id = ?")
                .bind(id)
                .fetch_all(pool)
                .await?
        }
        _ => return Ok(()),
    };
    for d in ids {
        reindex_document(pool, d).await?;
    }
    Ok(())
}

pub async fn rebuild_all(pool: &crate::sql::Pool) -> anyhow::Result<usize> {
    crate::sql::query("DELETE FROM documents_fts")
        .execute(pool)
        .await?;
    let ids: Vec<i64> = crate::sql::scalar("SELECT id FROM documents WHERE deleted_at IS NULL")
        .fetch_all(pool)
        .await?;
    for id in &ids {
        reindex_document(pool, *id).await?;
    }
    Ok(ids.len())
}

fn quote(term: &str) -> String {
    format!("\"{}\"", term.replace('"', "\"\""))
}

/// Translate a user query (phrases, AND/OR/NOT, `prefix*`, `field:term`) into an FTS5 MATCH expression.
/// Every term is quoted, so user input can never inject FTS syntax.
pub fn to_fts_query(q: &str) -> Option<String> {
    let mut parts: Vec<String> = vec![];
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
        let mut expr = quote(core.trim());
        if prefix {
            expr.push('*');
        }
        if let Some(f) = field {
            expr = format!("{f} : {expr}");
        }
        match pending_op.take() {
            Some("NOT") if !parts.is_empty() => {
                parts.push(format!("NOT {expr}"));
            }
            Some("OR") if !parts.is_empty() => {
                parts.push(format!("OR {expr}"));
            }
            _ => {
                if !parts.is_empty() {
                    parts.push(format!("AND {expr}"));
                } else {
                    parts.push(expr);
                }
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join(" "))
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
    use super::to_fts_query;
    #[test]
    fn query_translation() {
        assert_eq!(to_fts_query("foo bar").unwrap(), "\"foo\" AND \"bar\"");
        assert_eq!(
            to_fts_query("\"exact phrase\" OR inv*").unwrap(),
            "\"exact phrase\" OR \"inv\"*"
        );
        assert_eq!(
            to_fts_query("title:report NOT draft").unwrap(),
            "title : \"report\" AND NOT \"draft\"".replace("AND NOT", "NOT")
        );
        // user input can never inject FTS syntax
        assert_eq!(to_fts_query("a\" OR \"b").unwrap(), "\"a\"\"\" OR \"b\"");
        assert!(to_fts_query("   ").is_none());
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
            "year" => today.checked_sub_months(chrono::Months::new(n * 12))?,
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
    }
}
