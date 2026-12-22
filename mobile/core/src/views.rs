//! Saved views: paperless-ngx filter rules, applied to the library on the phone.
use crate::store::fts_query;
use rusqlite::types::ToSql;
use serde_json::Value;

type Binds = Vec<Box<dyn ToSql>>;

fn like(v: &str) -> String {
    let v = v
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{v}%")
}

/// The conditions of a view as SQL over `docs d`, or `None` if one of them needs the server.
pub fn sql(view: &Value, binds: &mut Binds) -> Option<String> {
    let rules = view["filter_rules"].as_array()?;
    let mut w: Vec<String> = vec![];
    let mut done = vec![];
    for r in rules {
        let ty = r["rule_type"].as_i64()?;
        // "one of" and "none of" rules come once per value and belong together
        let grouped = matches!(ty, 17 | 22 | 26..=31 | 33 | 35 | 39 | 40);
        if grouped {
            if done.contains(&ty) {
                continue;
            }
            done.push(ty);
        }
        let v = r["value"].as_str().map(str::trim);
        let text = v.unwrap_or("");
        let yes = matches!(text, "true" | "True" | "1");
        let not = if yes { "" } else { "NOT " };
        // ids are numbers, so they can stand in the SQL
        let ids = || -> Option<String> {
            let mut all = vec![];
            for r in rules
                .iter()
                .filter(|r| if grouped { r["rule_type"] == ty } else { false })
            {
                for x in r["value"]
                    .as_str()
                    .unwrap_or("")
                    .split(',')
                    .filter(|x| !x.trim().is_empty())
                {
                    all.push(x.trim().parse::<i64>().ok()?.to_string());
                }
            }
            (!all.is_empty()).then(|| all.join(","))
        };
        let number = || text.parse::<i64>().ok();
        let json = |k: &str| format!("json_extract(d.server, '$.{k}')");
        let is = |col: String| match v {
            None | Some("") => Some(format!("{col} IS NULL")),
            Some(x) => x.parse::<i64>().ok().map(|x| format!("{col} = {x}")),
        };
        let date = |col: &str, op: &str, binds: &mut Binds| {
            let day: String = text.chars().take(10).collect();
            binds.push(Box::new(day));
            format!("substr({col}, 1, 10) {op} ?")
        };
        let field = |cond: String| {
            format!("EXISTS (SELECT 1 FROM json_each(d.server, '$.custom_fields') f WHERE {cond})")
        };
        let words = |cols: &str, binds: &mut Binds| {
            let q = fts_query(text)?;
            let q = if cols.is_empty() {
                q
            } else {
                format!("{{{cols}}} : ({q})")
            };
            binds.push(Box::new(q));
            Some("d.id IN (SELECT rowid FROM docs_fts WHERE docs_fts MATCH ?)".to_string())
        };
        let cond = match ty {
            0 => {
                binds.push(Box::new(like(text)));
                "d.title LIKE ? ESCAPE '\\'".into()
            }
            1 => {
                binds.push(Box::new(like(text)));
                "d.content LIKE ? ESCAPE '\\'".into()
            }
            2 => is("d.asn".into())?,
            3 => is("d.correspondent".into())?,
            4 => is("d.document_type".into())?,
            5 => format!(
                "{not}EXISTS (SELECT 1 FROM doc_tags x JOIN entities e ON e.kind = 'tags' AND e.id = x.tag WHERE x.doc = d.id AND json_extract(e.raw, '$.is_inbox_tag') = 1)"
            ),
            6 => format!(
                "EXISTS (SELECT 1 FROM doc_tags x WHERE x.doc = d.id AND x.tag = {})",
                number()?
            ),
            7 => format!("{not}EXISTS (SELECT 1 FROM doc_tags x WHERE x.doc = d.id)"),
            8 => date("d.created", "<", binds),
            9 => date("d.created", ">", binds),
            10 => format!("CAST(substr(d.created, 1, 4) AS INTEGER) = {}", number()?),
            11 => format!("CAST(substr(d.created, 6, 2) AS INTEGER) = {}", number()?),
            12 => format!("CAST(substr(d.created, 9, 2) AS INTEGER) = {}", number()?),
            13 => date("d.added", "<", binds),
            14 => date("d.added", ">", binds),
            15 => date("d.modified", "<", binds),
            16 => date("d.modified", ">", binds),
            17 => format!(
                "NOT EXISTS (SELECT 1 FROM doc_tags x WHERE x.doc = d.id AND x.tag IN ({}))",
                ids()?
            ),
            18 => format!("d.asn IS {}NULL", if yes { "" } else { "NOT " }),
            // a search with operators or fields means more than its words
            20 if text.contains(['"', ':', '*', '(', ')', '[', '-'])
                || text
                    .split_whitespace()
                    .any(|w| matches!(w, "AND" | "OR" | "NOT")) =>
            {
                return None;
            }
            20 => words("", binds)?,
            19 | 49 => words("title content", binds)?,
            48 => words("title", binds)?,
            22 => format!(
                "EXISTS (SELECT 1 FROM doc_tags x WHERE x.doc = d.id AND x.tag IN ({}))",
                ids()?
            ),
            23 => format!("d.asn > {}", number()?),
            24 => format!("d.asn < {}", number()?),
            25 => is(json("storage_path"))?,
            26 => format!("d.correspondent IN ({})", ids()?),
            27 => format!("coalesce(d.correspondent, -1) NOT IN ({})", ids()?),
            28 => format!("d.document_type IN ({})", ids()?),
            29 => format!("coalesce(d.document_type, -1) NOT IN ({})", ids()?),
            30 => format!("{} IN ({})", json("storage_path"), ids()?),
            31 => format!("coalesce({}, -1) NOT IN ({})", json("storage_path"), ids()?),
            32 => is(json("owner"))?,
            33 => format!("{} IN ({})", json("owner"), ids()?),
            34 => format!("{} IS {}NULL", json("owner"), if yes { "" } else { "NOT " }),
            35 => format!("coalesce({}, -1) NOT IN ({})", json("owner"), ids()?),
            38 => field(format!("json_extract(f.value, '$.field') = {}", number()?)),
            39 => field(format!("json_extract(f.value, '$.field') IN ({})", ids()?)),
            40 => format!(
                "NOT {}",
                field(format!("json_extract(f.value, '$.field') IN ({})", ids()?))
            ),
            41 => format!("{not}{}", field("1".into())),
            43 => date("d.created", "<=", binds),
            44 => date("d.created", ">=", binds),
            45 => date("d.added", "<=", binds),
            46 => date("d.added", ">=", binds),
            47 => {
                binds.push(Box::new(text.to_string()));
                format!("{} = ?", json("mime_type"))
            }
            // similar documents, sharing, custom field conditions, and whatever comes later
            _ => return None,
        };
        w.push(cond);
    }
    Some(if w.is_empty() {
        "1".into()
    } else {
        w.join(" AND ")
    })
}

/// The view's own order, else newest first.
pub fn order(view: &Value) -> &'static str {
    let up = !view["sort_reverse"].as_bool().unwrap_or(false);
    match (view["sort_field"].as_str().unwrap_or(""), up) {
        ("created", true) => "d.created, d.id DESC",
        ("added", true) => "d.added, d.id DESC",
        ("added", false) => "d.added DESC, d.id DESC",
        ("modified", true) => "d.modified, d.id DESC",
        ("modified", false) => "d.modified DESC, d.id DESC",
        ("title", true) => "d.title COLLATE NOCASE, d.id DESC",
        ("title", false) => "d.title COLLATE NOCASE DESC, d.id DESC",
        ("archive_serial_number", true) => "d.asn, d.id DESC",
        ("archive_serial_number", false) => "d.asn DESC, d.id DESC",
        ("correspondent__name", true) => {
            "(SELECT name FROM entities WHERE kind = 'correspondents' AND id = d.correspondent) COLLATE NOCASE, d.id DESC"
        }
        ("correspondent__name", false) => {
            "(SELECT name FROM entities WHERE kind = 'correspondents' AND id = d.correspondent) COLLATE NOCASE DESC, d.id DESC"
        }
        ("document_type__name", true) => {
            "(SELECT name FROM entities WHERE kind = 'document_types' AND id = d.document_type) COLLATE NOCASE, d.id DESC"
        }
        ("document_type__name", false) => {
            "(SELECT name FROM entities WHERE kind = 'document_types' AND id = d.document_type) COLLATE NOCASE DESC, d.id DESC"
        }
        _ => "d.created DESC, d.id DESC",
    }
}
