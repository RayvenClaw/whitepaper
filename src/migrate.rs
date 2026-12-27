//! `export`: writes a bundle in the format of paperless-ngx's `document_exporter` (manifest.json and files), complete and
//! exact enough for its `document_importer`: nobody has to stay here because of their documents.
//! Reading such bundles is in `import.rs`.
use crate::{api::misc, sql, state::AppState};
use anyhow::{Context, Result, ensure};
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    io::{BufWriter, Write},
    path::Path,
};

/// The manifest while it is written, one record after the other: the texts of all documents would fill the memory.
struct Manifest {
    out: BufWriter<std::fs::File>,
    records: usize,
}

impl Manifest {
    fn add(&mut self, mut record: Value, model: &str, id: i64) -> Result<()> {
        record["model"] = model.into();
        record["pk"] = id.into();
        self.out
            .write_all(if self.records == 0 { b"[\n" } else { b",\n" })?;
        serde_json::to_writer(&mut self.out, &record)?;
        self.records += 1;
        Ok(())
    }
}

/// Where paperless-ngx keeps a value of such a custom field.
fn column_of(data_type: &str) -> &'static str {
    match data_type {
        "url" => "value_url",
        "date" => "value_date",
        "boolean" => "value_bool",
        "integer" => "value_int",
        "float" => "value_float",
        "monetary" => "value_monetary",
        "documentlink" => "value_document_ids",
        "select" => "value_select",
        "longtext" => "value_long_text",
        _ => "value_text",
    }
}

fn parsed(text: Option<String>) -> Value {
    text.and_then(|t| serde_json::from_str(&t).ok())
        .unwrap_or(Value::Null)
}

/// What an export has, and what it could not have.
#[derive(Default)]
pub struct Exported {
    pub documents: usize,
    /// Accounts whose password only this program can check.
    pub passwords: usize,
    /// Documents that are left out, and why.
    pub problems: Vec<String>,
}

pub async fn export(st: &AppState, dir: &Path) -> Result<Exported> {
    std::fs::create_dir_all(dir.join("files"))
        .with_context(|| format!("creating {}", dir.display()))?;
    let mut done = Exported::default();
    // without its end nobody takes it for a complete one
    let unfinished = dir.join("manifest.json.part");
    let mut m = Manifest {
        out: BufWriter::new(std::fs::File::create(&unfinished)?),
        records: 0,
    };

    // kinds of objects and permissions, which the other records refer to by number
    let mut kinds: HashMap<&str, i64> = HashMap::new();
    let mut permissions: HashMap<String, i64> = HashMap::new();
    for (n, model) in (1..).zip(misc::MODELS) {
        kinds.insert(model, n);
        let f = json!({"app_label": misc::app_of(model), "model": model});
        m.add(json!({"fields": f}), "contenttypes.contenttype", n)?;
        for action in ["add", "change", "delete", "view"] {
            let (id, codename) = (permissions.len() as i64 + 1, format!("{action}_{model}"));
            let f = json!({"name": format!("Can {action} {model}"), "content_type": n, "codename": codename});
            m.add(json!({"fields": f}), "auth.permission", id)?;
            permissions.insert(codename, id);
        }
    }
    let numbers = |codenames: Option<String>| -> Vec<i64> {
        parsed(codenames)
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|p| permissions.get(p.as_str()?).copied())
            .collect()
    };

    for r in sql::query("SELECT id, name, permissions FROM groups ORDER BY id")
        .fetch_all(&st.pool)
        .await?
    {
        let f = json!({"name": r.get::<String, _>("name"), "permissions": numbers(r.get("permissions"))});
        m.add(json!({"fields": f}), "auth.group", r.get("id"))?;
    }
    for r in sql::query("SELECT * FROM users ORDER BY id")
        .fetch_all(&st.pool)
        .await?
    {
        let id: i64 = r.get("id");
        let groups: Vec<i64> =
            sql::scalar("SELECT group_id FROM user_groups WHERE user_id = ? ORDER BY group_id")
                .bind(id)
                .fetch_all(&st.pool)
                .await?;
        let password: String = r.get("password_hash");
        done.passwords += usize::from(!password.starts_with("pbkdf2_"));
        let f = json!({
            "password": password, "last_login": r.get::<Option<String>, _>("last_login"), "is_superuser": r.get::<i64, _>("is_superuser") != 0,
            "username": r.get::<String, _>("username"), "first_name": r.get::<String, _>("first_name"), "last_name": r.get::<String, _>("last_name"),
            "email": r.get::<String, _>("email"), "is_staff": r.get::<i64, _>("is_staff") != 0, "is_active": r.get::<i64, _>("is_active") != 0,
            "date_joined": r.get::<String, _>("date_joined"), "groups": groups, "user_permissions": numbers(r.get("permissions")),
        });
        m.add(json!({"fields": f}), "auth.user", id)?;
        if let Some(settings) = settings_of(st, id).await? {
            let f = json!({"user": id, "settings": settings});
            m.add(json!({"fields": f}), "documents.uisettings", id)?;
        }
    }

    for (model, table) in [
        ("documents.correspondent", "correspondents"),
        ("documents.documenttype", "document_types"),
        ("documents.storagepath", "storage_paths"),
        ("documents.tag", "tags"),
    ] {
        for r in sql::query(format!("SELECT * FROM {table} ORDER BY id"))
            .fetch_all(&st.pool)
            .await?
        {
            let mut f = json!({
                "name": r.get::<String, _>("name"), "match": r.get::<String, _>("match"), "matching_algorithm": r.get::<i64, _>("matching_algorithm"),
                "is_insensitive": r.get::<i64, _>("is_insensitive") != 0, "owner": r.get::<Option<i64>, _>("owner_id"),
            });
            if table == "tags" {
                f["color"] = r.get::<String, _>("color").into();
                f["is_inbox_tag"] = (r.get::<i64, _>("is_inbox_tag") != 0).into();
            }
            if table == "storage_paths" {
                f["path"] = r.get::<String, _>("path").into();
            }
            m.add(json!({"fields": f}), model, r.get("id"))?;
        }
    }
    let mut columns: HashMap<i64, &str> = HashMap::new();
    for r in sql::query("SELECT * FROM custom_fields ORDER BY id")
        .fetch_all(&st.pool)
        .await?
    {
        let (id, kind): (i64, String) = (r.get("id"), r.get("data_type"));
        columns.insert(id, column_of(&kind));
        let f = json!({"name": r.get::<String, _>("name"), "data_type": kind, "extra_data": parsed(r.get("extra_data")), "created": r.get::<String, _>("created")});
        m.add(json!({"fields": f}), "documents.customfield", id)?;
    }

    let mut rules = 0;
    for r in sql::query("SELECT * FROM saved_views ORDER BY id")
        .fetch_all(&st.pool)
        .await?
    {
        let id: i64 = r.get("id");
        let columns = parsed(r.get("display_fields"));
        let f = json!({
            "name": r.get::<String, _>("name"), "owner": r.get::<Option<i64>, _>("owner_id"), "icon": r.get::<Option<String>, _>("icon").unwrap_or_else(|| "funnel".into()),
            "sort_field": r.get::<Option<String>, _>("sort_field"), "sort_reverse": r.get::<i64, _>("sort_reverse") != 0,
            "page_size": r.get::<Option<i64>, _>("page_size"), "display_mode": r.get::<Option<String>, _>("display_mode"), "display_fields": columns,
        });
        m.add(json!({"fields": f}), "documents.savedview", id)?;
        for rule in parsed(r.get("filter_rules"))
            .as_array()
            .into_iter()
            .flatten()
        {
            rules += 1;
            let value = match &rule["value"] {
                Value::Null => Value::Null,
                Value::String(v) => json!(v),
                other => json!(other.to_string()),
            };
            let f = json!({"saved_view": id, "rule_type": rule["rule_type"], "value": value});
            m.add(json!({"fields": f}), "documents.savedviewfilterrule", rules)?;
        }
    }

    let ids: Vec<i64> = sql::scalar("SELECT id FROM documents WHERE filename != '' ORDER BY id")
        .fetch_all(&st.pool)
        .await?;
    let mut here = std::collections::HashSet::new();
    for id in ids {
        // the server may be giving it another name right now
        let mut record = document(st, dir, id).await;
        for _ in 0..3 {
            if record.is_ok() {
                break;
            }
            tokio::time::sleep(std::time::Duration::from_millis(200)).await;
            record = document(st, dir, id).await;
        }
        match record {
            Ok(Some(r)) => {
                m.add(r, "documents.document", id)?;
                here.insert(id);
                done.documents += 1;
            }
            // deleted for good in the meantime
            Ok(None) => {}
            Err(e) => done.problems.push(format!("document {id}: {e:#}")),
        }
    }

    // what belongs to documents that are not in the export would keep others from reading it
    let theirs = |r: &sql::Row| here.contains(&r.get::<i64, _>("document_id"));
    for r in sql::query("SELECT * FROM notes ORDER BY id")
        .fetch_all(&st.pool)
        .await?
        .iter()
        .filter(|r| theirs(r))
    {
        let f = json!({"note": r.get::<String, _>("note"), "format": r.get::<String, _>("format"), "created": r.get::<String, _>("created"), "document": r.get::<i64, _>("document_id"), "user": r.get::<Option<i64>, _>("user_id")});
        m.add(json!({"fields": f}), "documents.note", r.get("id"))?;
    }
    for r in sql::query("SELECT * FROM custom_field_instances ORDER BY id")
        .fetch_all(&st.pool)
        .await?
        .iter()
        .filter(|r| theirs(r))
    {
        let field: i64 = r.get("field_id");
        let mut f = json!({"document": r.get::<i64, _>("document_id"), "field": field});
        if let Some(column) = columns.get(&field) {
            f[*column] = parsed(r.get("value"));
        }
        m.add(
            json!({"fields": f}),
            "documents.customfieldinstance",
            r.get("id"),
        )?;
    }
    for r in sql::query("SELECT * FROM share_links ORDER BY id")
        .fetch_all(&st.pool)
        .await?
        .iter()
        .filter(|r| theirs(r))
    {
        let f = json!({
            "slug": r.get::<String, _>("slug"), "document": r.get::<i64, _>("document_id"), "created": r.get::<String, _>("created"),
            "expiration": r.get::<Option<String>, _>("expiration"), "file_version": r.get::<String, _>("file_version"), "owner": r.get::<Option<i64>, _>("owner_id"),
        });
        m.add(json!({"fields": f}), "documents.sharelink", r.get("id"))?;
    }
    for (n, r) in (1..).zip(
        sql::query(
            "SELECT object_type, object_id, subject_type, subject_id, perm FROM object_perms",
        )
        .fetch_all(&st.pool)
        .await?,
    ) {
        let (kind, subject): (String, String) = (r.get("object_type"), r.get("subject_type"));
        let object: i64 = r.get("object_id");
        let codename = format!("{}_{kind}", r.get::<String, _>("perm"));
        let (Some(permission), Some(ct)) = (permissions.get(&codename), kinds.get(kind.as_str()))
        else {
            continue;
        };
        if kind == "document" && !here.contains(&object) {
            continue;
        }
        let f = json!({"permission": permission, "content_type": ct, "object_pk": object.to_string(), subject.as_str(): r.get::<i64, _>("subject_id")});
        m.add(
            json!({"fields": f}),
            &format!("guardian.{subject}objectpermission"),
            n,
        )?;
    }

    m.out.write_all(b"\n]\n")?;
    m.out.into_inner()?.sync_all()?;
    // the version paperless-ngx compares with its own
    let about = json!({"version": st.cfg.compat_version, "whitepaper": st.cfg.version});
    std::fs::write(dir.join("metadata.json"), about.to_string())?;
    std::fs::rename(&unfinished, dir.join("manifest.json"))?;
    Ok(done)
}

/// The settings of an account. Which views it has on its start page and in its menu is among them, as with paperless-ngx.
async fn settings_of(st: &AppState, user: i64) -> Result<Option<Value>> {
    let stored: Option<String> = sql::scalar("SELECT settings FROM ui_settings WHERE user_id = ?")
        .bind(user)
        .fetch_optional(&st.pool)
        .await?;
    let mut settings = match parsed(stored) {
        Value::Object(o) => o,
        _ => Default::default(),
    };
    if !settings.contains_key("saved_views") {
        let mut shown = json!({});
        for (key, column) in [
            ("dashboard_views_visible_ids", "show_on_dashboard"),
            ("sidebar_views_visible_ids", "show_in_sidebar"),
        ] {
            let ids: Vec<i64> = sql::scalar(format!(
                "SELECT id FROM saved_views WHERE {column} = 1 AND (owner_id IS NULL OR owner_id = ?) ORDER BY id"
            ))
            .bind(user)
            .fetch_all(&st.pool)
            .await?;
            if !ids.is_empty() {
                shown[key] = json!(ids);
            }
        }
        if shown != json!({}) {
            settings.insert("saved_views".into(), shown);
        }
    }
    Ok((!settings.is_empty()).then_some(Value::Object(settings)))
}

/// Copies the files of a document and makes its record. `None` if it is gone.
async fn document(st: &AppState, dir: &Path, id: i64) -> Result<Option<Value>> {
    let Some(r) = sql::query("SELECT * FROM documents WHERE id = ?")
        .bind(id)
        .fetch_optional(&st.pool)
        .await?
    else {
        return Ok(None);
    };
    let tags: Vec<i64> =
        sql::scalar("SELECT tag_id FROM document_tags WHERE document_id = ? ORDER BY tag_id")
            .bind(id)
            .fetch_all(&st.pool)
            .await?;
    let filename: String = r.get("filename");
    let sent: Option<String> = r.get("original_filename");
    let archived: Option<String> = r.get("archive_filename");
    let copy = |from: std::path::PathBuf, to: &str| -> Result<()> {
        std::fs::copy(&from, dir.join(to))
            .with_context(|| format!("copying {}", from.display()))?;
        Ok(())
    };
    // only the ending of the name people gave it: that may have anything in it, and any length
    let ending: String = Path::new(sent.as_deref().unwrap_or(&filename))
        .extension()
        .and_then(|e| e.to_str())
        .filter(|e| e.len() <= 10 && e.chars().all(|c| c.is_ascii_alphanumeric()))
        .map(|e| format!(".{e}"))
        .unwrap_or_default();
    let name = format!("files/{id:07}{ending}");
    copy(st.cfg.originals_dir().join(&filename), &name)?;
    let mut rec = json!({
        "fields": {
            "title": r.get::<String, _>("title"), "content": r.get::<String, _>("content"), "mime_type": r.get::<String, _>("mime_type"),
            "checksum": r.get::<String, _>("checksum"), "archive_checksum": r.get::<Option<String>, _>("archive_checksum"),
            "created": r.get::<String, _>("created"), "modified": r.get::<String, _>("modified"), "added": r.get::<String, _>("added"),
            "filename": filename, "archive_filename": archived, "original_filename": sent, "deleted_at": r.get::<Option<String>, _>("deleted_at"),
            "archive_serial_number": r.get::<Option<i64>, _>("archive_serial_number"), "page_count": r.get::<Option<i64>, _>("page_count"),
            "correspondent": r.get::<Option<i64>, _>("correspondent_id"), "document_type": r.get::<Option<i64>, _>("document_type_id"),
            "storage_path": r.get::<Option<i64>, _>("storage_path_id"), "owner": r.get::<Option<i64>, _>("owner_id"), "tags": tags,
        },
        "__exported_file_name__": name,
    });
    if let Some(a) = archived {
        let name = format!("files/{id:07}-archive.pdf");
        copy(st.cfg.archive_dir().join(a), &name)?;
        rec["__exported_archive_name__"] = name.into();
    }
    let thumb = st.cfg.thumbs_dir().join(format!("{id:07}.webp"));
    if thumb.exists() {
        let name = format!("files/{id:07}-thumbnail.webp");
        copy(thumb, &name)?;
        rec["__exported_thumbnail_name__"] = name.into();
    }
    for (key, pages) in [
        (
            "__whitepaper_crops__",
            crate::crops::export(&st.pool, id).await?,
        ),
        (
            "__whitepaper_looks__",
            crate::looks::export(&st.pool, id).await?,
        ),
    ] {
        if pages != json!([]) {
            rec[key] = pages;
        }
    }
    Ok(Some(rec))
}

/// `whitepaper export`.
pub async fn command(st: &AppState, dir: &Path) -> Result<()> {
    let done = export(st, dir).await?;
    println!("exported {} documents to {}", done.documents, dir.display());
    if done.passwords > 0 {
        println!(
            "paperless-ngx cannot check the passwords of {} accounts; set new ones there with `manage.py changepassword`",
            done.passwords
        );
    }
    ensure!(
        done.problems.is_empty(),
        "{} documents could not be exported, all others are:\n  {}",
        done.problems.len(),
        done.problems.join("\n  ")
    );
    Ok(())
}
