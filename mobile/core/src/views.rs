//! Saved views: paperless-ngx filter rules, applied to the library on the phone.
use crate::store::{Filter, IN_INBOX, NOW, fts_query};
use rusqlite::types::ToSql;
use serde_json::{Value, json};

type Binds = Vec<Box<dyn ToSql>>;
/// Parameters for the server's document list.
pub type Query = Vec<(String, String)>;

fn like(v: &str) -> String {
    let v = v
        .replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_");
    format!("%{v}%")
}

/// A condition on one custom field, with the operators the server knows; `None` for those only it can apply.
pub fn field_sql(id: i64, op: &str, v: &Value, binds: &mut Binds) -> Option<String> {
    let there = |cond: &str| {
        format!(
            "(d.field_count > 0 AND EXISTS (SELECT 1 FROM json_each({NOW}, '$.custom_fields') f WHERE json_extract(f.value, '$.field') = {id}{cond}))"
        )
    };
    let value = "json_extract(f.value, '$.value')";
    let bound: Box<dyn ToSql> = match v {
        Value::Bool(b) => Box::new(*b as i64),
        Value::Number(n) if n.is_i64() => Box::new(n.as_i64()),
        Value::Number(n) => Box::new(n.as_f64()),
        Value::String(s) if op == "icontains" => Box::new(like(s)),
        Value::String(s) => Box::new(s.clone()),
        _ => return None,
    };
    let cond = match op {
        "exists" => {
            let is = there("");
            return Some(if v == &json!(false) {
                format!("NOT {is}")
            } else {
                is
            });
        }
        "exact" => format!(" AND {value} = ?"),
        "gt" => format!(" AND {value} > ?"),
        "lt" => format!(" AND {value} < ?"),
        "gte" => format!(" AND {value} >= ?"),
        "lte" => format!(" AND {value} <= ?"),
        "icontains" => format!(" AND {value} LIKE ? ESCAPE '\\'"),
        _ => return None,
    };
    binds.push(bound);
    Some(there(&cond))
}

/// `[3, "gte", 5]`, or several of them: `["AND", […]]`, `["OR", […]]`, `["NOT", …]`.
fn fields_sql(q: &Value, binds: &mut Binds) -> Option<String> {
    let a = q.as_array()?;
    if let (Some(id), Some(op), Some(v)) = (a.first()?.as_i64(), a.get(1)?.as_str(), a.get(2)) {
        return field_sql(id, op, v, binds);
    }
    let of = a.get(1)?;
    match a[0].as_str()? {
        "NOT" => fields_sql(of, binds).map(|c| format!("NOT {c}")),
        w @ ("AND" | "OR") => {
            let l: Option<Vec<_>> = (of.as_array()?.iter())
                .map(|q| fields_sql(q, binds))
                .collect();
            let l = l.filter(|l| !l.is_empty())?;
            Some(format!("({})", l.join(&format!(" {w} "))))
        }
        _ => None,
    }
}

/// What the server calls each kind of rule (frontend/src/rules.ts has the same list).
const RULES: [&str; 50] = [
    "title__icontains",
    "content__icontains",
    "archive_serial_number",
    "correspondent__id",
    "document_type__id",
    "is_in_inbox",
    "tags__id__all",
    "is_tagged",
    "created__date__lt",
    "created__date__gt",
    "created__year",
    "created__month",
    "created__day",
    "added__date__lt",
    "added__date__gt",
    "modified__date__lt",
    "modified__date__gt",
    "tags__id__none",
    "archive_serial_number__isnull",
    "title_content",
    "query",
    "more_like_id",
    "tags__id__in",
    "archive_serial_number__gt",
    "archive_serial_number__lt",
    "storage_path__id",
    "correspondent__id__in",
    "correspondent__id__none",
    "document_type__id__in",
    "document_type__id__none",
    "storage_path__id__in",
    "storage_path__id__none",
    "owner__id",
    "owner__id__in",
    "owner__isnull",
    "owner__id__none",
    "custom_fields__icontains",
    "shared_by__id",
    "custom_fields__id__all",
    "custom_fields__id__in",
    "custom_fields__id__none",
    "has_custom_fields",
    "custom_field_query",
    "created__date__lte",
    "created__date__gte",
    "added__date__lte",
    "added__date__gte",
    "mime_type",
    "title_search",
    "text",
];

/// A view as a question for the server's document list, in the view's order.
pub fn query(view: &Value) -> Query {
    let mut out = Query::new();
    for r in view["filter_rules"].as_array().into_iter().flatten() {
        let name = r["rule_type"].as_u64().and_then(|t| RULES.get(t as usize));
        // one this server does not know either
        let Some(name) = name else { continue };
        let v = r["value"].as_str().unwrap_or("");
        // "is nobody" is another question than "is number …"
        if v.is_empty()
            && [
                "correspondent__id",
                "document_type__id",
                "storage_path__id",
                "owner__id",
            ]
            .contains(name)
        {
            out.push((name.replace("__id", "__isnull"), "true".into()));
            continue;
        }
        match out.iter_mut().find(|(n, _)| n == name) {
            Some((n, old)) if n == "custom_field_query" => *old = format!("[\"AND\",[{old},{v}]]"),
            Some((n, old)) if n.contains("__id") => *old = format!("{old},{v}"),
            Some((_, old)) => *old = v.into(),
            None => out.push((name.to_string(), v.into())),
        }
    }
    if let Some(f) = view["sort_field"].as_str().filter(|f| !f.is_empty()) {
        let down = view["sort_reverse"] == true;
        out.push((
            "ordering".into(),
            format!("{}{f}", if down { "-" } else { "" }),
        ));
    }
    out
}

/// Whether a search means more than its words: phrases, fields, AND, OR, NOT, prefixes.
pub fn has_operators(text: &str) -> bool {
    text.contains(['"', ':', '*', '(', ')', '[', '-'])
        || text
            .split_whitespace()
            .any(|w| matches!(w, "AND" | "OR" | "NOT"))
}

/// The conditions chosen on the phone as the rules of a saved view, as every client of the server reads them.
/// The files on this phone are nothing the server knows of, so that one is left out.
pub fn rules(f: &Filter, base: Option<&Value>) -> Vec<Value> {
    let rule = |t: i64, v: Option<String>| json!({"rule_type": t, "value": v});
    let mut out: Vec<Value> = base
        .and_then(|v| v["filter_rules"].as_array().cloned())
        .unwrap_or_default();
    if !f.text.trim().is_empty() {
        out.push(rule(20, Some(f.text.trim().into())));
    }
    out.extend(f.tags.iter().map(|t| rule(6, Some(t.to_string()))));
    out.extend(f.without.iter().map(|t| rule(17, Some(t.to_string()))));
    if f.untagged {
        out.push(rule(7, Some("false".into())));
    }
    for (t, v) in [
        (3, f.correspondent),
        (4, f.document_type),
        (25, f.storage_path),
    ] {
        if let Some(id) = v {
            out.push(rule(t, (id != 0).then(|| id.to_string())));
        }
    }
    if f.inbox {
        out.push(rule(5, Some("true".into())));
    }
    for (t, day) in [(44, &f.from), (43, &f.to)] {
        if !day.is_empty() {
            out.push(rule(t, Some(day.clone())));
        }
    }
    if let Some((id, op, v)) = &f.field {
        out.push(rule(42, Some(json!([id, op, v]).to_string())));
    }
    out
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
        let json = |k: &str| format!("json_extract({NOW}, '$.{k}')");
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
            format!(
                "(d.field_count > 0 AND EXISTS (SELECT 1 FROM json_each({NOW}, '$.custom_fields') f WHERE {cond}))"
            )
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
            5 => format!("{not}{IN_INBOX}"),
            6 => format!(
                "d.id IN (SELECT doc FROM doc_tags WHERE tag = {})",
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
                "d.id NOT IN (SELECT doc FROM doc_tags WHERE tag IN ({}))",
                ids()?
            ),
            18 => format!("d.asn IS {}NULL", if yes { "" } else { "NOT " }),
            // a search with operators or fields means more than its words
            20 if has_operators(text) => return None,
            20 => words("", binds)?,
            19 | 49 => words("title content", binds)?,
            48 => words("title", binds)?,
            22 => format!(
                "d.id IN (SELECT doc FROM doc_tags WHERE tag IN ({}))",
                ids()?
            ),
            23 => format!("d.asn > {}", number()?),
            24 => format!("d.asn < {}", number()?),
            25 => is("d.storage_path".into())?,
            26 => format!("d.correspondent IN ({})", ids()?),
            27 => format!("coalesce(d.correspondent, -1) NOT IN ({})", ids()?),
            28 => format!("d.document_type IN ({})", ids()?),
            29 => format!("coalesce(d.document_type, -1) NOT IN ({})", ids()?),
            30 => format!("d.storage_path IN ({})", ids()?),
            31 => format!("coalesce(d.storage_path, -1) NOT IN ({})", ids()?),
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
            42 => fields_sql(&serde_json::from_str(text).ok()?, binds)?,
            43 => date("d.created", "<=", binds),
            44 => date("d.created", ">=", binds),
            45 => date("d.added", "<=", binds),
            46 => date("d.added", ">=", binds),
            47 => {
                binds.push(Box::new(text.to_string()));
                format!("{} = ?", json("mime_type"))
            }
            // similar documents, sharing, and whatever comes later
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
        ("page_count", true) => "d.page_count, d.id DESC",
        ("page_count", false) => "d.page_count DESC, d.id DESC",
        ("title", true) => "name_key(d.title), d.id DESC",
        ("title", false) => "name_key(d.title) DESC, d.id DESC",
        ("archive_serial_number", true) => "d.asn, d.id DESC",
        ("archive_serial_number", false) => "d.asn DESC, d.id DESC",
        ("correspondent__name", true) => {
            "name_key((SELECT name FROM entities WHERE kind = 'correspondents' AND id = d.correspondent)), d.id DESC"
        }
        ("correspondent__name", false) => {
            "name_key((SELECT name FROM entities WHERE kind = 'correspondents' AND id = d.correspondent)) DESC, d.id DESC"
        }
        ("document_type__name", true) => {
            "name_key((SELECT name FROM entities WHERE kind = 'document_types' AND id = d.document_type)), d.id DESC"
        }
        ("document_type__name", false) => {
            "name_key((SELECT name FROM entities WHERE kind = 'document_types' AND id = d.document_type)) DESC, d.id DESC"
        }
        _ => "d.created DESC, d.id DESC",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::{
        Order, Store, put_doc, put_entity,
        tests::{TempDir, server_doc},
    };

    fn ids(s: &Store, f: &Filter) -> Vec<i64> {
        s.list(f, 100, 0).unwrap().iter().map(|d| d.id).collect()
    }

    #[test]
    fn what_can_be_filtered_on_the_web_page_can_be_here() {
        let d = TempDir::new();
        let mut s = Store::open(&d.0).unwrap();
        let mut a = server_doc(1, "Bill");
        a["custom_fields"] = json!([{"field": 4, "value": 12}, {"field": 5, "value": "EUR12.50"}]);
        a["tags"] = json!([1]);
        a["correspondent"] = json!(null);
        a["storage_path"] = json!(8);
        a["page_count"] = json!(3);
        put_doc(&s.db, &a).unwrap();
        let mut b = server_doc(2, "Letter");
        b["custom_fields"] = json!([{"field": 4, "value": 3}]);
        b["tags"] = json!([]);
        b["page_count"] = json!(9);
        put_doc(&s.db, &b).unwrap();
        let of = |s: &Store, f: Filter| ids(s, &f);
        let field = |op: &str, v: Value| Filter {
            field: Some((4, op.into(), v)),
            ..Default::default()
        };
        assert_eq!(of(&s, field("gte", json!(10))), [1]);
        assert_eq!(of(&s, field("exact", json!(3))), [2]);
        let f = Filter {
            field: Some((5, "icontains".into(), json!("12.5"))),
            ..Default::default()
        };
        assert_eq!(of(&s, f), [1]);
        let f = Filter {
            field: Some((5, "exists".into(), json!(false))),
            ..Default::default()
        };
        assert_eq!(of(&s, f), [2]);
        let f = Filter {
            untagged: true,
            ..Default::default()
        };
        assert_eq!(of(&s, f), [2]);
        let f = Filter {
            without: vec![1],
            ..Default::default()
        };
        assert_eq!(of(&s, f), [2]);
        let none = Filter {
            storage_path: Some(0),
            ..Default::default()
        };
        assert_eq!(of(&s, none.clone()), [2]);
        let by = |order, reverse| Filter {
            order,
            reverse,
            ..Default::default()
        };
        assert_eq!(of(&s, by(Order::Pages, false)), [2, 1]);
        assert_eq!(of(&s, by(Order::Pages, true)), [1, 2]);
        for o in Order::ALL {
            assert_eq!(of(&s, by(o, true)).len(), 2, "{o:?}");
        }
        // an edit that was not sent yet counts already
        let edit = json!({"storage_path": 8, "custom_fields": [{"field": 4, "value": 50}]});
        s.edit_fields(2, edit.as_object().unwrap().clone()).unwrap();
        assert!(of(&s, none).is_empty());
        assert_eq!(of(&s, field("gte", json!(20))), [2]);
        // the same, saved as a view
        let f = Filter {
            text: "bill".into(),
            tags: vec![1],
            correspondent: Some(0),
            field: Some((4, "gte".into(), json!(10))),
            ..Default::default()
        };
        assert_eq!(ids(&s, &f), [1]);
        let v = json!({"id": 9, "name": "v", "filter_rules": rules(&f, None)});
        put_entity(&s.db, "saved_views", &v).unwrap();
        let saved = Filter {
            view: Some(9),
            ..Default::default()
        };
        assert_eq!(ids(&s, &saved), [1]);
        let q = query(&v);
        assert!(
            q.contains(&("correspondent__isnull".into(), "true".into())),
            "{q:?}"
        );
        assert!(
            q.contains(&("custom_field_query".into(), "[4,\"gte\",10]".into())),
            "{q:?}"
        );
    }

    #[test]
    fn views_take_small_and_capital_umlauts_for_the_same() {
        let d = TempDir::new();
        let s = Store::open(&d.0).unwrap();
        for (id, t) in [(1, "Österreich"), (2, "Osten")] {
            put_doc(&s.db, &server_doc(id, t)).unwrap();
        }
        let v =
            json!({"id": 7, "name": "Austria", "filter_rules": [{"rule_type": 0, "value": "öST"}]});
        put_entity(&s.db, "saved_views", &v).unwrap();
        let f = Filter {
            view: Some(7),
            ..Default::default()
        };
        assert_eq!(ids(&s, &f), [1]);
    }

    #[test]
    fn views_only_the_server_can_apply_show_what_it_found() {
        let d = TempDir::new();
        let s = Store::open(&d.0).unwrap();
        for (id, t) in [(1, "One"), (2, "Two"), (3, "Three")] {
            put_doc(&s.db, &server_doc(id, t)).unwrap();
        }
        let v = json!({"id": 7, "name": "Similar", "sort_field": "created", "sort_reverse": true,
            "filter_rules": [{"rule_type": 21, "value": "1"}, {"rule_type": 20, "value": "tax OR rent"}]});
        put_entity(&s.db, "saved_views", &v).unwrap();
        assert!(!s.views().unwrap()[0].usable);
        let (id, q) = s.views_for_the_server().unwrap().remove(0);
        assert_eq!(id, 7);
        assert!(q.contains(&("more_like_id".into(), "1".into())));
        assert!(q.contains(&("ordering".into(), "-created".into())));
        s.set_json("view_ids", &json!({"7": [3, 2]})).unwrap();
        assert!(s.views().unwrap()[0].usable);
        let f = Filter {
            view: Some(7),
            ..Default::default()
        };
        assert_eq!(s.count(&f).unwrap(), 2);
        // a search the server answered, in its order
        let f = Filter {
            text: "one OR two".into(),
            found: Some(("one OR two".into(), vec![2, 1])),
            order: Order::Relevance,
            ..Default::default()
        };
        assert_eq!(ids(&s, &f), [2, 1]);
        // typed on: the answer is one to another question
        let f = Filter {
            text: "three".into(),
            ..f
        };
        assert_eq!(ids(&s, &f), [3]);
    }

    #[test]
    fn words_are_completed_as_they_are_written() {
        let d = TempDir::new();
        let s = Store::open(&d.0).unwrap();
        put_doc(&s.db, &server_doc(1, "Größe der Straße")).unwrap();
        assert_eq!(s.complete("mul").unwrap(), ["müllabfuhr"]);
        assert_eq!(s.complete("Grö").unwrap(), ["größe"]);
        assert!(s.complete("m").unwrap().is_empty() && s.complete("zz").unwrap().is_empty());
    }
}
