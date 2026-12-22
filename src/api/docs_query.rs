//! Document list filtering/ordering (the filter vocabulary of paperless-ngx's DocumentFilterSet).
use super::util::*;
use crate::auth::AuthUser;
use serde_json::Value;

pub struct DocQuery {
    pub qb: Qb,
    pub fts: Option<String>,
    pub order: String,
    pub more_like: Option<i64>,
}

fn date_filter(qb: &mut Qb, col: &str, field: &str, key: &str, val: &str) -> bool {
    let Some(rest) = key.strip_prefix(field) else {
        return false;
    };
    let (op, sql_col) = match rest {
        "__date__gt" | "__gt" => (">", format!("date({col})")),
        "__date__gte" | "__gte" => (">=", format!("date({col})")),
        "__date__lt" | "__lt" => ("<", format!("date({col})")),
        "__date__lte" | "__lte" => ("<=", format!("date({col})")),
        "__year" => ("=", format!("CAST(strftime('%Y', {col}) AS INTEGER)")),
        "__month" => ("=", format!("CAST(strftime('%m', {col}) AS INTEGER)")),
        "__day" => ("=", format!("CAST(strftime('%d', {col}) AS INTEGER)")),
        _ => return false,
    };
    let b = if rest.starts_with("__date") || rest.starts_with("__g") || rest.starts_with("__l") {
        Bind::Text(val.chars().take(10).collect())
    } else {
        Bind::Int(val.parse().unwrap_or(-1))
    };
    qb.push(format!("{sql_col} {op} ?"), vec![b]);
    true
}

fn rel_filter(qb: &mut Qb, col: &str, field: &str, key: &str, val: &str) -> bool {
    let Some(rest) = key.strip_prefix(field) else {
        return false;
    };
    let ids = || {
        val.split(',')
            .filter_map(|x| x.trim().parse::<i64>().ok())
            .collect::<Vec<_>>()
    };
    match rest {
        "__id" | "__id__in" | "" => {
            qb.in_list(col, &ids(), false);
            true
        }
        "__id__none" => {
            qb.in_list(&format!("coalesce({col}, -1)"), &ids(), true);
            true
        }
        "__isnull" => {
            qb.push(
                format!(
                    "{col} IS {}NULL",
                    if matches!(val, "true" | "1" | "True") {
                        ""
                    } else {
                        "NOT "
                    }
                ),
                vec![],
            );
            true
        }
        _ => false,
    }
}

pub fn build(u: &AuthUser, p: &Params) -> DocQuery {
    let mut qb = Qb::default();
    qb.push("d.deleted_at IS NULL", vec![]);
    qb.push(u.visible("document", "d"), vec![]);
    let mut fts = None;
    let mut more_like = None;
    for (k, v) in p {
        let k = k.as_str();
        if k == "id" || k == "id__in" {
            let ids: Vec<i64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            qb.in_list("d.id", &ids, false);
            continue;
        }
        if k == "id__none" {
            let ids: Vec<i64> = v.split(',').filter_map(|x| x.trim().parse().ok()).collect();
            qb.in_list("d.id", &ids, true);
            continue;
        }
        if text_lookup(&mut qb, "d.title", "title", k, v) {
            continue;
        }
        if text_lookup(&mut qb, "d.content", "content", k, v) {
            continue;
        }
        if text_lookup(&mut qb, "d.original_filename", "original_filename", k, v) {
            continue;
        }
        if text_lookup(&mut qb, "d.checksum", "checksum", k, v) {
            continue;
        }
        if text_lookup(&mut qb, "d.mime_type", "mime_type", k, v) {
            continue;
        }
        if date_filter(&mut qb, "d.created", "created", k, v) {
            continue;
        }
        if date_filter(&mut qb, "d.added", "added", k, v) {
            continue;
        }
        if date_filter(&mut qb, "d.modified", "modified", k, v) {
            continue;
        }
        if rel_filter(&mut qb, "d.correspondent_id", "correspondent", k, v) {
            continue;
        }
        if rel_filter(&mut qb, "d.document_type_id", "document_type", k, v) {
            continue;
        }
        if rel_filter(&mut qb, "d.storage_path_id", "storage_path", k, v) {
            continue;
        }
        if rel_filter(&mut qb, "d.owner_id", "owner", k, v) {
            continue;
        }
        let ids = || {
            v.split(',')
                .filter_map(|x| x.trim().parse::<i64>().ok())
                .collect::<Vec<i64>>()
        };
        match k {
            "title_content" => qb.push("(d.title LIKE ? ESCAPE '\\' OR d.content LIKE ? ESCAPE '\\')", vec![Bind::Text(format!("%{}%", like_escape(v))), Bind::Text(format!("%{}%", like_escape(v)))]),
            "archive_serial_number" => qb.push("d.archive_serial_number = ?", vec![Bind::Int(v.parse().unwrap_or(-1))]),
            "archive_serial_number__gt" => qb.push("d.archive_serial_number > ?", vec![Bind::Int(v.parse().unwrap_or(0))]),
            "archive_serial_number__gte" => qb.push("d.archive_serial_number >= ?", vec![Bind::Int(v.parse().unwrap_or(0))]),
            "archive_serial_number__lt" => qb.push("d.archive_serial_number < ?", vec![Bind::Int(v.parse().unwrap_or(0))]),
            "archive_serial_number__lte" => qb.push("d.archive_serial_number <= ?", vec![Bind::Int(v.parse().unwrap_or(0))]),
            "archive_serial_number__isnull" => qb.push(format!("d.archive_serial_number IS {}NULL", if matches!(v.as_str(), "true" | "1" | "True") { "" } else { "NOT " }), vec![]),
            "tags__id__all" => for t in ids() { qb.push("EXISTS (SELECT 1 FROM document_tags x WHERE x.document_id = d.id AND x.tag_id = ?)", vec![Bind::Int(t)]) },
            "tags__id" | "tags__id__in" => {
                let ids = ids();
                if ids.is_empty() { qb.push("1=0", vec![]) } else {
                    let ph = vec!["?"; ids.len()].join(",");
                    qb.push(format!("EXISTS (SELECT 1 FROM document_tags x WHERE x.document_id = d.id AND x.tag_id IN ({ph}))"), ids.into_iter().map(Bind::Int).collect());
                }
            }
            "tags__id__none" => {
                let ids = ids();
                if !ids.is_empty() {
                    let ph = vec!["?"; ids.len()].join(",");
                    qb.push(format!("NOT EXISTS (SELECT 1 FROM document_tags x WHERE x.document_id = d.id AND x.tag_id IN ({ph}))"), ids.into_iter().map(Bind::Int).collect());
                }
            }
            "is_tagged" => qb.push(format!("{}EXISTS (SELECT 1 FROM document_tags x WHERE x.document_id = d.id)", if matches!(v.as_str(), "true" | "1" | "True") { "" } else { "NOT " }), vec![]),
            "is_in_inbox" => qb.push(format!("{}EXISTS (SELECT 1 FROM document_tags x JOIN tags t ON t.id = x.tag_id WHERE x.document_id = d.id AND t.is_inbox_tag = 1)", if matches!(v.as_str(), "true" | "1" | "True") { "" } else { "NOT " }), vec![]),
            "tags__name__icontains" | "tags__name__iexact" | "tags__name__istartswith" => {
                let like = match k { "tags__name__iexact" => like_escape(v), "tags__name__istartswith" => format!("{}%", like_escape(v)), _ => format!("%{}%", like_escape(v)) };
                qb.push("EXISTS (SELECT 1 FROM document_tags x JOIN tags t ON t.id = x.tag_id WHERE x.document_id = d.id AND t.name LIKE ? ESCAPE '\\')", vec![Bind::Text(like)]);
            }
            "correspondent__name__icontains" | "correspondent__name__iexact" | "correspondent__name__istartswith" => {
                let like = match k { "correspondent__name__iexact" => like_escape(v), "correspondent__name__istartswith" => format!("{}%", like_escape(v)), _ => format!("%{}%", like_escape(v)) };
                qb.push("d.correspondent_id IN (SELECT id FROM correspondents WHERE name LIKE ? ESCAPE '\\')", vec![Bind::Text(like)]);
            }
            "document_type__name__icontains" | "document_type__name__iexact" | "document_type__name__istartswith" => {
                let like = match k { "document_type__name__iexact" => like_escape(v), "document_type__name__istartswith" => format!("{}%", like_escape(v)), _ => format!("%{}%", like_escape(v)) };
                qb.push("d.document_type_id IN (SELECT id FROM document_types WHERE name LIKE ? ESCAPE '\\')", vec![Bind::Text(like)]);
            }
            "has_duplicates" => qb.push(format!("{}EXISTS (SELECT 1 FROM documents o WHERE o.checksum = d.checksum AND o.id != d.id AND o.deleted_at IS NULL)", if matches!(v.as_str(), "true" | "1" | "True") { "" } else { "NOT " }), vec![]),
            "shared_by__id" => qb.push("(d.owner_id = ? AND EXISTS (SELECT 1 FROM object_perms op WHERE op.object_type = 'document' AND op.object_id = d.id))", vec![Bind::Int(v.parse().unwrap_or(-1))]),
            "custom_fields__icontains" => qb.push("EXISTS (SELECT 1 FROM custom_field_instances x JOIN custom_fields f ON f.id = x.field_id WHERE x.document_id = d.id AND (f.name LIKE ? ESCAPE '\\' OR x.value LIKE ? ESCAPE '\\'))", vec![Bind::Text(format!("%{}%", like_escape(v))), Bind::Text(format!("%{}%", like_escape(v)))]),
            "has_custom_fields" => qb.push(format!("{}EXISTS (SELECT 1 FROM custom_field_instances x WHERE x.document_id = d.id)", if matches!(v.as_str(), "true" | "1" | "True") { "" } else { "NOT " }), vec![]),
            "custom_fields__id__all" => for f in ids() { qb.push("EXISTS (SELECT 1 FROM custom_field_instances x WHERE x.document_id = d.id AND x.field_id = ?)", vec![Bind::Int(f)]) },
            "custom_fields__id__in" => {
                let ids = ids();
                if ids.is_empty() { qb.push("1=0", vec![]) } else {
                    let ph = vec!["?"; ids.len()].join(",");
                    qb.push(format!("EXISTS (SELECT 1 FROM custom_field_instances x WHERE x.document_id = d.id AND x.field_id IN ({ph}))"), ids.into_iter().map(Bind::Int).collect());
                }
            }
            "custom_fields__id__none" => {
                let ids = ids();
                if !ids.is_empty() {
                    let ph = vec!["?"; ids.len()].join(",");
                    qb.push(format!("NOT EXISTS (SELECT 1 FROM custom_field_instances x WHERE x.document_id = d.id AND x.field_id IN ({ph}))"), ids.into_iter().map(Bind::Int).collect());
                }
            }
            "custom_field_query" => {
                if let Ok(j) = serde_json::from_str::<Value>(v) {
                    let mut binds = vec![];
                    if let Some(sql) = cfq(&j, &mut binds) { qb.push(sql, binds); } else { qb.push("1=0", vec![]); }
                }
            }
            "text" | "title_search" => {
                // plain words: every word must occur (title only for `title_search`)
                let words: Vec<String> = v.split_whitespace().filter(|w| !w.is_empty()).map(|w| format!("\"{}\"", w.replace('"', "\"\""))).collect();
                if words.is_empty() { continue; }
                let col = if k == "title_search" { "title : " } else { "{title content} : " };
                let expr = words.iter().map(|w| format!("{col}{w}")).collect::<Vec<_>>().join(" AND ");
                fts = Some(match fts { Some(prev) => format!("({prev}) AND ({expr})"), None => expr });
            }
            "query" | "search" => {
                let (text, ranges) = crate::search::extract_date_ranges(v, chrono::Utc::now().date_naive());
                for r in &ranges {
                    let col = format!("date(d.{})", r.field);
                    if let Some(f) = r.from { qb.push(format!("{col} >= ?"), vec![Bind::Text(f.to_string())]); }
                    if let Some(t) = r.to { qb.push(format!("{col} <= ?"), vec![Bind::Text(t.to_string())]); }
                }
                let v = &text;
                if v.trim().is_empty() && !ranges.is_empty() { continue; }
                if let Some(q) = crate::search::to_fts_query(v) {
                    fts = Some(match fts { Some(prev) => format!("({prev}) AND ({q})"), None => q });
                } else if !v.trim().is_empty() {
                    qb.push("1=0", vec![]);
                }
            }
            "more_like_id" => more_like = v.parse().ok(),
            _ => {}
        }
    }
    let order = order_sql(p, fts.is_some() || more_like.is_some());
    DocQuery {
        qb,
        fts,
        order,
        more_like,
    }
}

fn field_ref(f: &Value) -> Option<(String, Vec<Bind>)> {
    match f {
        Value::String(name) => Some((
            "(SELECT id FROM custom_fields WHERE name = ? COLLATE NOCASE)".into(),
            vec![Bind::Text(name.clone())],
        )),
        Value::Number(n) => Some(("?".into(), vec![Bind::Int(n.as_i64()?)])),
        _ => None,
    }
}

/// Compile a `custom_field_query` expression tree into SQL.
fn cfq(j: &Value, binds: &mut Vec<Bind>) -> Option<String> {
    let arr = j.as_array()?;
    // a condition may start with the numeric id of its field instead of a name
    let head = arr.first()?.as_str().unwrap_or_default();
    match head.to_uppercase().as_str() {
        op @ ("AND" | "OR") if arr.len() == 2 && arr[1].is_array() => {
            let mut parts = vec![];
            for e in arr[1].as_array()? {
                parts.push(cfq(e, binds)?);
            }
            if parts.is_empty() {
                return None;
            }
            Some(format!(
                "({})",
                parts.join(if op == "AND" { " AND " } else { " OR " })
            ))
        }
        "NOT" if arr.len() == 2 => Some(format!("(NOT {})", cfq(&arr[1], binds)?)),
        _ => {
            if arr.len() != 3 {
                return None;
            }
            let (fsql, fb) = field_ref(&arr[0])?;
            let op = arr[1].as_str()?;
            let val = &arr[2];
            let cond: String;
            let mut vb: Vec<Bind> = vec![];
            let jv = |b: &mut Vec<Bind>, v: &Value| match v {
                Value::Number(n) if n.is_i64() => b.push(Bind::Int(n.as_i64().unwrap())),
                Value::Number(n) => b.push(Bind::Real(n.as_f64().unwrap_or(0.0))),
                Value::Bool(x) => b.push(Bind::Int(*x as i64)),
                Value::String(s) => b.push(Bind::Text(s.clone())),
                other => b.push(Bind::Text(other.to_string())),
            };
            match op {
                "exists" => {
                    let want = val.as_bool().unwrap_or(true);
                    binds.extend(fb);
                    return Some(format!(
                        "({}EXISTS (SELECT 1 FROM custom_field_instances x WHERE x.document_id = d.id AND x.field_id = {fsql}))",
                        if want { "" } else { "NOT " }
                    ));
                }
                "isnull" => {
                    let want = val.as_bool().unwrap_or(true);
                    cond = format!(
                        "x.value IS {}NULL OR x.value = 'null'",
                        if want { "" } else { "NOT " }
                    );
                    let c = if want {
                        cond
                    } else {
                        "x.value IS NOT NULL AND x.value != 'null'".to_string()
                    };
                    binds.extend(fb);
                    return Some(format!(
                        "EXISTS (SELECT 1 FROM custom_field_instances x WHERE x.document_id = d.id AND x.field_id = {fsql} AND ({c}))"
                    ));
                }
                "exact" => {
                    cond = "json_extract(x.value, '$') = ?".into();
                    jv(&mut vb, val);
                }
                "in" => {
                    let items = val.as_array()?;
                    if items.is_empty() {
                        return None;
                    }
                    cond = format!(
                        "json_extract(x.value, '$') IN ({})",
                        vec!["?"; items.len()].join(",")
                    );
                    for i in items {
                        jv(&mut vb, i);
                    }
                }
                "icontains" => {
                    cond = "json_extract(x.value, '$') LIKE ? ESCAPE '\\'".into();
                    vb.push(Bind::Text(format!("%{}%", like_escape(val.as_str()?))));
                }
                "istartswith" => {
                    cond = "json_extract(x.value, '$') LIKE ? ESCAPE '\\'".into();
                    vb.push(Bind::Text(format!("{}%", like_escape(val.as_str()?))));
                }
                "iendswith" => {
                    cond = "json_extract(x.value, '$') LIKE ? ESCAPE '\\'".into();
                    vb.push(Bind::Text(format!("%{}", like_escape(val.as_str()?))));
                }
                "gt" | "gte" | "lt" | "lte" => {
                    let sym = match op {
                        "gt" => ">",
                        "gte" => ">=",
                        "lt" => "<",
                        _ => "<=",
                    };
                    cond = format!("json_extract(x.value, '$') {sym} ?");
                    jv(&mut vb, val);
                }
                "range" => {
                    let r = val.as_array()?;
                    if r.len() != 2 {
                        return None;
                    }
                    cond = "json_extract(x.value, '$') BETWEEN ? AND ?".into();
                    jv(&mut vb, &r[0]);
                    jv(&mut vb, &r[1]);
                }
                "contains" => {
                    cond = "EXISTS (SELECT 1 FROM json_each(x.value) je WHERE je.value = ?)".into();
                    jv(&mut vb, val);
                }
                _ => return None,
            }
            binds.extend(fb);
            binds.extend(vb);
            Some(format!(
                "EXISTS (SELECT 1 FROM custom_field_instances x WHERE x.document_id = d.id AND x.field_id = {fsql} AND {cond})"
            ))
        }
    }
}

fn order_sql(p: &Params, searching: bool) -> String {
    let default = if searching { "-score" } else { "-created" };
    let spec = p
        .get1("ordering")
        .filter(|s| !s.is_empty())
        .unwrap_or(default);
    let mut parts = vec![];
    for f in spec.split(',').filter(|s| !s.is_empty()) {
        let (desc, f) = f.strip_prefix('-').map(|x| (true, x)).unwrap_or((false, f));
        let col = match f {
            "created" => "d.created".to_string(),
            "added" => "d.added".to_string(),
            "modified" => "d.modified".to_string(),
            "title" => "d.title COLLATE NOCASE".to_string(),
            "correspondent__name" | "correspondent" => {
                "(SELECT name FROM correspondents WHERE id = d.correspondent_id) COLLATE NOCASE"
                    .to_string()
            }
            "document_type__name" | "document_type" => {
                "(SELECT name FROM document_types WHERE id = d.document_type_id) COLLATE NOCASE"
                    .to_string()
            }
            "storage_path__name" => {
                "(SELECT name FROM storage_paths WHERE id = d.storage_path_id) COLLATE NOCASE"
                    .to_string()
            }
            "archive_serial_number" => "d.archive_serial_number".to_string(),
            "num_notes" => "(SELECT count(*) FROM notes n WHERE n.document_id = d.id)".to_string(),
            "owner" => "d.owner_id".to_string(),
            "page_count" => "d.page_count".to_string(),
            "id" => "d.id".to_string(),
            "score" if searching => "s.score".to_string(),
            "original_filename" => "d.original_filename COLLATE NOCASE".to_string(),
            _ => continue,
        };
        // bm25 scores are negative: smaller is better, so "-score" (best first) is ascending
        let dir = if f == "score" {
            if desc { "ASC" } else { "DESC" }
        } else if desc {
            "DESC"
        } else {
            "ASC"
        };
        parts.push(format!("{col} {dir}"));
    }
    if parts.is_empty() {
        parts.push("d.created DESC".into());
    }
    parts.push("d.id DESC".into());
    parts.join(", ")
}
