//! `import` / `export`: paperless-ngx exporter bundles (manifest.json + files), IDs preserved.
use crate::{auth, state::AppState};
use anyhow::{Context, Result, bail};
use md5::Md5;
use serde_json::{Map, Value, json};
use sha2::{Digest, Sha256};
use std::path::Path;

fn fields(r: &Value) -> &Map<String, Value> {
    static EMPTY: std::sync::OnceLock<Map<String, Value>> = std::sync::OnceLock::new();
    r.get("fields")
        .and_then(|f| f.as_object())
        .unwrap_or_else(|| EMPTY.get_or_init(Map::new))
}
fn s(f: &Map<String, Value>, k: &str) -> String {
    f.get(k).and_then(|v| v.as_str()).unwrap_or("").to_string()
}
fn os(f: &Map<String, Value>, k: &str) -> Option<String> {
    f.get(k).and_then(|v| v.as_str()).map(str::to_string)
}
fn i(f: &Map<String, Value>, k: &str) -> Option<i64> {
    f.get(k).and_then(|v| v.as_i64())
}
fn b(f: &Map<String, Value>, k: &str, d: bool) -> i64 {
    f.get(k).and_then(|v| v.as_bool()).unwrap_or(d) as i64
}
/// Django permission lists: pks (resolved through `auth.permission`), `[codename, app, model]` natural keys, or plain codenames.
fn perms(
    f: &Map<String, Value>,
    k: &str,
    names: &std::collections::HashMap<i64, String>,
) -> String {
    let v: Vec<Value> = f
        .get(k)
        .and_then(|v| v.as_array())
        .map(|a| {
            a.iter()
                .filter_map(|p| match p {
                    Value::Array(x) => x.first().cloned(),
                    Value::String(_) => Some(p.clone()),
                    Value::Number(n) => n
                        .as_i64()
                        .and_then(|i| names.get(&i))
                        .map(|c| Value::String(c.clone())),
                    _ => None,
                })
                .collect()
        })
        .unwrap_or_default();
    Value::Array(v).to_string()
}

fn checksum_ok(bytes: &[u8], expected: &str) -> bool {
    match expected.len() {
        32 => crate::enc::hex(Md5::digest(bytes)) == expected.to_lowercase(),
        64 => crate::enc::hex(Sha256::digest(bytes)) == expected.to_lowercase(),
        _ => true,
    }
}

fn load_manifests(dir: &Path) -> Result<Vec<Value>> {
    let mut out = vec![];
    let mut found = false;
    let mut names: Vec<_> = std::fs::read_dir(dir)?
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.extension().is_some_and(|e| e == "json")
                && p.file_name()
                    .is_some_and(|n| n.to_string_lossy().contains("manifest"))
        })
        .collect();
    names.sort();
    for p in names {
        found = true;
        let v: Value = serde_json::from_slice(&std::fs::read(&p)?)
            .with_context(|| format!("parsing {}", p.display()))?;
        out.extend(v.as_array().cloned().unwrap_or_default());
    }
    if !found {
        bail!("no manifest.json found in {}", dir.display());
    }
    Ok(out)
}

pub async fn import(st: &AppState, dir: &Path, force: bool) -> Result<()> {
    let records = load_manifests(dir)?;
    let n_users: i64 = crate::sql::scalar("SELECT count(*) FROM users")
        .fetch_one(&st.pool)
        .await?;
    let n_docs: i64 = crate::sql::scalar("SELECT count(*) FROM documents")
        .fetch_one(&st.pool)
        .await?;
    if n_docs > 0 && !force {
        bail!("target database already contains documents; use an empty data directory");
    }
    // verify all file checksums before changing anything
    let mut problems = vec![];
    for r in records
        .iter()
        .filter(|r| r["model"] == "documents.document")
    {
        let f = fields(r);
        if let (Some(name), Some(sum)) = (r["__exported_file_name__"].as_str(), os(f, "checksum")) {
            match std::fs::read(dir.join(name)) {
                Ok(bytes) => {
                    if !checksum_ok(&bytes, &sum) {
                        problems.push(format!("checksum mismatch: {name}"));
                    }
                }
                Err(_) => problems.push(format!("missing file: {name}")),
            }
        }
    }
    if !problems.is_empty() && !force {
        bail!(
            "verification failed:\n  {}\n(use --force to import anyway)",
            problems.join("\n  ")
        );
    }
    for p in &problems {
        tracing::warn!("{p}");
    }

    let mut tx = st.pool.begin().await?;
    let by_model = |m: &str| {
        records
            .iter()
            .filter(move |r| r["model"] == m)
            .collect::<Vec<_>>()
    };
    let pnames: std::collections::HashMap<i64, String> = by_model("auth.permission")
        .iter()
        .filter_map(|r| Some((r["pk"].as_i64()?, s(fields(r), "codename"))))
        .collect();
    let ctypes: std::collections::HashMap<i64, String> = by_model("contenttypes.contenttype")
        .iter()
        .filter_map(|r| Some((r["pk"].as_i64()?, s(fields(r), "model"))))
        .collect();
    for r in by_model("auth.group") {
        let f = fields(r);
        crate::sql::query("INSERT OR REPLACE INTO groups (id, name, permissions) VALUES (?,?,?)")
            .bind(r["pk"].as_i64())
            .bind(s(f, "name"))
            .bind(perms(f, "permissions", &pnames))
            .execute(&mut *tx)
            .await?;
    }
    for r in by_model("auth.user") {
        let f = fields(r);
        let id = r["pk"].as_i64();
        crate::sql::query("INSERT OR REPLACE INTO users (id, username, password_hash, first_name, last_name, email, is_superuser, is_staff, is_active, date_joined, last_login, permissions) VALUES (?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(id).bind(s(f, "username")).bind(s(f, "password")).bind(s(f, "first_name")).bind(s(f, "last_name")).bind(s(f, "email")).bind(b(f, "is_superuser", false)).bind(b(f, "is_staff", false)).bind(b(f, "is_active", true))
            .bind(os(f, "date_joined").unwrap_or_else(|| chrono::Utc::now().to_rfc3339())).bind(os(f, "last_login")).bind(perms(f, "user_permissions", &pnames)).execute(&mut *tx).await?;
        for g in f
            .get("groups")
            .and_then(|g| g.as_array())
            .into_iter()
            .flatten()
            .filter_map(|g| g.as_i64())
        {
            crate::sql::query("INSERT OR IGNORE INTO user_groups (user_id, group_id) VALUES (?,?)")
                .bind(id)
                .bind(g)
                .execute(&mut *tx)
                .await?;
        }
    }
    for r in by_model("authtoken.token") {
        let f = fields(r);
        if let (Some(key), Some(uid)) = (r["pk"].as_str(), i(f, "user")) {
            crate::sql::query(
                "INSERT OR IGNORE INTO tokens (key_hash, user_id, created) VALUES (?,?,?)",
            )
            .bind(auth::token_hash(key))
            .bind(uid)
            .bind(os(f, "created").unwrap_or_else(|| chrono::Utc::now().to_rfc3339()))
            .execute(&mut *tx)
            .await?;
        }
    }
    for (model, table) in [
        ("documents.correspondent", "correspondents"),
        ("documents.documenttype", "document_types"),
        ("documents.storagepath", "storage_paths"),
        ("documents.tag", "tags"),
    ] {
        for r in by_model(model) {
            let f = fields(r);
            let extra_col = match table {
                "tags" => ", color, is_inbox_tag",
                "storage_paths" => ", path",
                _ => "",
            };
            let extra_ph = match table {
                "tags" => ",?,?",
                "storage_paths" => ",?",
                _ => "",
            };
            let sql = format!(
                "INSERT OR REPLACE INTO {table} (id, name, \"match\", matching_algorithm, is_insensitive, owner_id{extra_col}) VALUES (?,?,?,?,?,?{extra_ph})"
            );
            let mut q = crate::sql::query(&sql)
                .bind(r["pk"].as_i64())
                .bind(s(f, "name"))
                .bind(s(f, "match"))
                .bind(i(f, "matching_algorithm").unwrap_or(1))
                .bind(b(f, "is_insensitive", true))
                .bind(i(f, "owner"));
            if table == "tags" {
                q = q
                    .bind(os(f, "color").unwrap_or_else(|| "#a6cee3".into()))
                    .bind(b(f, "is_inbox_tag", false));
            }
            if table == "storage_paths" {
                q = q.bind(s(f, "path"));
            }
            q.execute(&mut *tx).await?;
        }
    }
    for r in by_model("documents.customfield") {
        let f = fields(r);
        crate::sql::query("INSERT OR REPLACE INTO custom_fields (id, name, data_type, extra_data, created) VALUES (?,?,?,?,?)").bind(r["pk"].as_i64()).bind(s(f, "name")).bind(s(f, "data_type"))
            .bind(f.get("extra_data").filter(|v| !v.is_null()).map(|v| v.to_string())).bind(os(f, "created").unwrap_or_else(|| chrono::Utc::now().to_rfc3339())).execute(&mut *tx).await?;
    }
    let mut imported = 0;
    // paperless-ngx 3.x file versions are separate rows pointing at a root document; whitepaper keeps one
    // document per root and takes the newest version's file and text.
    let docs = by_model("documents.document");
    let mut latest: std::collections::HashMap<i64, &Value> = Default::default();
    for r in docs
        .iter()
        .filter(|r| i(fields(r), "root_document").is_some())
    {
        let root = i(fields(r), "root_document").unwrap();
        if latest
            .get(&root)
            .is_none_or(|cur| cur["pk"].as_i64() < r["pk"].as_i64())
        {
            latest.insert(root, r);
        }
    }
    for r in docs
        .into_iter()
        .filter(|r| i(fields(r), "root_document").is_none())
    {
        let f = fields(r);
        let id = r["pk"].as_i64().context("document without pk")?;
        let src = latest.get(&id).copied().unwrap_or(r);
        let sf = fields(src);
        let name = src["__exported_file_name__"]
            .as_str()
            .context("document without exported file")?;
        let bytes = std::fs::read(dir.join(name))?;
        let sum = crate::enc::hex(Sha256::digest(&bytes));
        let mime = os(sf, "mime_type").unwrap_or_else(|| "application/octet-stream".into());
        let orig_name = os(f, "original_filename")
            .or_else(|| os(sf, "original_filename"))
            .unwrap_or_else(|| {
                Path::new(name)
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default()
            });
        let created: String = os(f, "created")
            .unwrap_or_default()
            .chars()
            .take(10)
            .collect();
        let rel = format!(
            "{id:07}{}",
            Path::new(name)
                .extension()
                .map(|e| format!(".{}", e.to_string_lossy()))
                .unwrap_or_default()
        );
        std::fs::write(st.cfg.originals_dir().join(&rel), &bytes)?;
        let (mut arch_rel, mut arch_sum) = (None, None);
        if let Some(a) = src["__exported_archive_name__"].as_str() {
            let data = std::fs::read(dir.join(a))?;
            arch_sum = Some(crate::enc::hex(Sha256::digest(&data)));
            let ar = format!("{id:07}.pdf");
            std::fs::write(st.cfg.archive_dir().join(&ar), data)?;
            arch_rel = Some(ar);
        }
        if let Some(t) = src["__exported_thumbnail_name__"]
            .as_str()
            .or(r["__exported_thumbnail_name__"].as_str())
            && let Ok(data) = std::fs::read(dir.join(t))
        {
            std::fs::write(st.cfg.thumbs_dir().join(format!("{id:07}.webp")), data)?;
        }
        crate::sql::query("INSERT OR REPLACE INTO documents (id, title, content, mime_type, checksum, archive_checksum, created, modified, added, filename, archive_filename, original_filename, archive_serial_number, correspondent_id, document_type_id, storage_path_id, owner_id, page_count, deleted_at) VALUES (?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)")
            .bind(id).bind(s(f, "title")).bind(s(sf, "content")).bind(mime).bind(sum).bind(arch_sum).bind(if created.is_empty() { chrono::Utc::now().date_naive().to_string() } else { created })
            .bind(os(f, "modified").unwrap_or_else(|| chrono::Utc::now().to_rfc3339())).bind(os(f, "added").unwrap_or_else(|| chrono::Utc::now().to_rfc3339())).bind(rel).bind(arch_rel).bind(orig_name)
            .bind(i(f, "archive_serial_number")).bind(i(f, "correspondent")).bind(i(f, "document_type")).bind(i(f, "storage_path")).bind(i(f, "owner")).bind(i(sf, "page_count")).bind(os(f, "deleted_at")).execute(&mut *tx).await?;
        for t in f
            .get("tags")
            .and_then(|t| t.as_array())
            .into_iter()
            .flatten()
            .filter_map(|t| t.as_i64())
        {
            crate::sql::query(
                "INSERT OR IGNORE INTO document_tags (document_id, tag_id) VALUES (?,?)",
            )
            .bind(id)
            .bind(t)
            .execute(&mut *tx)
            .await?;
        }
        imported += 1;
    }
    for r in by_model("documents.note") {
        let f = fields(r);
        crate::sql::query("INSERT OR REPLACE INTO notes (id, document_id, note, created, user_id) VALUES (?,?,?,?,?)").bind(r["pk"].as_i64()).bind(i(f, "document")).bind(s(f, "note")).bind(os(f, "created").unwrap_or_default()).bind(i(f, "user")).execute(&mut *tx).await?;
    }
    for r in by_model("documents.customfieldinstance") {
        let f = fields(r);
        let (Some(doc), Some(field)) = (i(f, "document"), i(f, "field")) else {
            continue;
        };
        let val = [
            "value_text",
            "value_bool",
            "value_url",
            "value_date",
            "value_int",
            "value_float",
            "value_monetary",
            "value_document_ids",
            "value_select",
            "value_long_text",
        ]
        .iter()
        .filter_map(|k| f.get(*k))
        .find(|v| !v.is_null())
        .cloned()
        .unwrap_or(Value::Null);
        crate::sql::query("INSERT OR REPLACE INTO custom_field_instances (document_id, field_id, value) VALUES (?,?,?)").bind(doc).bind(field).bind(serde_json::to_string(&val)?).execute(&mut *tx).await?;
    }
    for r in by_model("documents.savedview") {
        let f = fields(r);
        let id = r["pk"].as_i64();
        let rules: Vec<Value> = by_model("documents.savedviewfilterrule").iter().filter(|x| i(fields(x), "saved_view") == id).map(|x| json!({"rule_type": i(fields(x), "rule_type"), "value": os(fields(x), "value")})).collect();
        crate::sql::query("INSERT OR REPLACE INTO saved_views (id, name, show_on_dashboard, show_in_sidebar, sort_field, sort_reverse, filter_rules, owner_id) VALUES (?,?,?,?,?,?,?,?)")
            .bind(id).bind(s(f, "name")).bind(b(f, "show_on_dashboard", false)).bind(b(f, "show_in_sidebar", false)).bind(os(f, "sort_field")).bind(b(f, "sort_reverse", false)).bind(Value::Array(rules).to_string()).bind(i(f, "owner")).execute(&mut *tx).await?;
    }
    for r in by_model("documents.uisettings") {
        let f = fields(r);
        if let Some(uid) = i(f, "user") {
            crate::sql::query(
                "INSERT OR REPLACE INTO ui_settings (user_id, settings) VALUES (?,?)",
            )
            .bind(uid)
            .bind(f.get("settings").cloned().unwrap_or(json!({})).to_string())
            .execute(&mut *tx)
            .await?;
        }
    }
    for (model, subject) in [
        ("guardian.userobjectpermission", "user"),
        ("guardian.groupobjectpermission", "group"),
    ] {
        for r in by_model(model) {
            let f = fields(r);
            let (Some(perm), Some(ct), Some(subj)) = (
                i(f, "permission").and_then(|p| pnames.get(&p)),
                i(f, "content_type").and_then(|c| ctypes.get(&c)),
                i(f, subject),
            ) else {
                continue;
            };
            let Some(obj) = s(f, "object_pk").parse::<i64>().ok() else {
                continue;
            };
            let (action, _) = perm.split_once('_').unwrap_or((perm.as_str(), ""));
            if action != "view" && action != "change" {
                continue;
            }
            crate::sql::query("INSERT OR IGNORE INTO object_perms (object_type, object_id, subject_type, subject_id, perm) VALUES (?,?,?,?,?)")
                .bind(ct).bind(obj).bind(subject).bind(subj).bind(action)
                .execute(&mut *tx)
                .await?;
        }
    }
    for r in by_model("documents.sharelink") {
        let f = fields(r);
        crate::sql::query("INSERT OR REPLACE INTO share_links (id, slug, document_id, created, expiration, file_version, owner_id) VALUES (?,?,?,?,?,?,?)").bind(r["pk"].as_i64()).bind(s(f, "slug")).bind(i(f, "document")).bind(os(f, "created").unwrap_or_default()).bind(os(f, "expiration")).bind(os(f, "file_version").unwrap_or_else(|| "archive".into())).bind(i(f, "owner")).execute(&mut *tx).await?;
    }
    tx.commit().await?;
    crate::search::rebuild_all(&st.pool).await?;
    println!(
        "imported {imported} documents ({} users already present before import: {n_users})",
        records.iter().filter(|r| r["model"] == "auth.user").count()
    );
    Ok(())
}

/// Import a backup file written by the Android app. Files that were still waiting on the phone to be
/// uploaded go into the consumption directory, where the server picks them up.
pub async fn import_phone_backup(
    st: &AppState,
    file: &Path,
    passphrase: Option<&str>,
    force: bool,
) -> Result<()> {
    let tmp = st
        .cfg
        .data_dir
        .join("tmp")
        .join(format!("import-{}", uuid::Uuid::new_v4()));
    std::fs::create_dir_all(&tmp)?;
    let res = async {
        let waiting = crate::backup::unpack_phone_backup(file, &tmp, passphrase)?;
        import(st, &tmp, force).await?;
        for (n, (from, name)) in waiting.iter().enumerate() {
            let mut to = st.cfg.consumption_dir.join(name);
            if to.exists() {
                to = st.cfg.consumption_dir.join(format!("{}-{name}", n + 1));
            }
            std::fs::copy(from, &to).with_context(|| format!("writing {}", to.display()))?;
        }
        if !waiting.is_empty() {
            println!(
                "{} files that had not been uploaded yet are in {}",
                waiting.len(),
                st.cfg.consumption_dir.display()
            );
        }
        Ok(())
    }
    .await;
    let _ = std::fs::remove_dir_all(&tmp);
    res
}

pub async fn export(st: &AppState, dir: &Path) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut m: Vec<Value> = vec![];
    // content types + permissions (pk based, as in Django fixtures) so the bundle is self-describing
    let mut perm_pk: std::collections::HashMap<String, i64> = Default::default();
    let mut ct_pk: std::collections::HashMap<String, i64> = Default::default();
    for (n, model) in crate::api::misc::MODELS.iter().enumerate() {
        let ct = n as i64 + 1;
        ct_pk.insert(model.to_string(), ct);
        m.push(json!({"model": "contenttypes.contenttype", "pk": ct, "fields": {"app_label": "documents", "model": model}}));
        for action in ["add", "change", "delete", "view"] {
            let pk = perm_pk.len() as i64 + 1;
            let codename = format!("{action}_{model}");
            m.push(json!({"model": "auth.permission", "pk": pk, "fields": {"name": format!("Can {action} {model}"), "content_type": ct, "codename": codename}}));
            perm_pk.insert(codename, pk);
        }
    }
    let ts = |x: Option<String>| x.map(Value::String).unwrap_or(Value::Null);
    for r in crate::sql::query("SELECT * FROM groups")
        .fetch_all(&st.pool)
        .await?
    {
        let perms: Vec<Value> = serde_json::from_str::<Vec<String>>(r.get("permissions"))
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                perm_pk
                    .get(p.as_str())
                    .map(|i| json!(i))
                    .unwrap_or(json!(p))
            })
            .collect();
        m.push(json!({"model": "auth.group", "pk": r.get::<i64, _>("id"), "fields": {"name": r.get::<String, _>("name"), "permissions": perms}}));
    }
    for r in crate::sql::query("SELECT * FROM users")
        .fetch_all(&st.pool)
        .await?
    {
        let id: i64 = r.get("id");
        let groups: Vec<i64> =
            crate::sql::scalar("SELECT group_id FROM user_groups WHERE user_id = ?")
                .bind(id)
                .fetch_all(&st.pool)
                .await?;
        let perms: Vec<Value> = serde_json::from_str::<Vec<String>>(r.get("permissions"))
            .unwrap_or_default()
            .into_iter()
            .map(|p| {
                perm_pk
                    .get(p.as_str())
                    .map(|i| json!(i))
                    .unwrap_or(json!(p))
            })
            .collect();
        m.push(json!({"model": "auth.user", "pk": id, "fields": {"password": r.get::<String, _>("password_hash"), "last_login": ts(r.get("last_login")), "is_superuser": r.get::<i64, _>("is_superuser") != 0,
            "username": r.get::<String, _>("username"), "first_name": r.get::<String, _>("first_name"), "last_name": r.get::<String, _>("last_name"), "email": r.get::<String, _>("email"),
            "is_staff": r.get::<i64, _>("is_staff") != 0, "is_active": r.get::<i64, _>("is_active") != 0, "date_joined": r.get::<String, _>("date_joined"), "groups": groups, "user_permissions": perms}}));
    }
    for (model, table) in [
        ("documents.correspondent", "correspondents"),
        ("documents.documenttype", "document_types"),
        ("documents.storagepath", "storage_paths"),
        ("documents.tag", "tags"),
    ] {
        for r in crate::sql::query(format!("SELECT * FROM {table}"))
            .fetch_all(&st.pool)
            .await?
        {
            let mut f = json!({"name": r.get::<String, _>("name"), "match": r.get::<String, _>("match"), "matching_algorithm": r.get::<i64, _>("matching_algorithm"), "is_insensitive": r.get::<i64, _>("is_insensitive") != 0, "owner": r.get::<Option<i64>, _>("owner_id")});
            if table == "tags" {
                f["color"] = r.get::<String, _>("color").into();
                f["is_inbox_tag"] = (r.get::<i64, _>("is_inbox_tag") != 0).into();
            }
            if table == "storage_paths" {
                f["path"] = r.get::<String, _>("path").into();
            }
            m.push(json!({"model": model, "pk": r.get::<i64, _>("id"), "fields": f}));
        }
    }
    for r in crate::sql::query("SELECT * FROM custom_fields")
        .fetch_all(&st.pool)
        .await?
    {
        m.push(json!({"model": "documents.customfield", "pk": r.get::<i64, _>("id"), "fields": {"name": r.get::<String, _>("name"), "data_type": r.get::<String, _>("data_type"),
            "extra_data": r.get::<Option<String>, _>("extra_data").and_then(|e| serde_json::from_str::<Value>(&e).ok()), "created": r.get::<String, _>("created")}}));
    }
    std::fs::create_dir_all(dir.join("files"))?;
    let mut n = 0;
    for r in crate::sql::query("SELECT * FROM documents WHERE deleted_at IS NULL ORDER BY id")
        .fetch_all(&st.pool)
        .await?
    {
        let id: i64 = r.get("id");
        let tags: Vec<i64> =
            crate::sql::scalar("SELECT tag_id FROM document_tags WHERE document_id = ?")
                .bind(id)
                .fetch_all(&st.pool)
                .await?;
        let orig: String = r
            .get::<Option<String>, _>("original_filename")
            .unwrap_or_else(|| format!("{id:07}"));
        let fname = format!("files/{id:07}_{}", orig.replace('/', "_"));
        std::fs::copy(
            st.cfg.originals_dir().join(r.get::<String, _>("filename")),
            dir.join(&fname),
        )?;
        let mut rec = json!({"model": "documents.document", "pk": id, "fields": {"title": r.get::<String, _>("title"), "content": r.get::<String, _>("content"), "mime_type": r.get::<String, _>("mime_type"),
            "checksum": r.get::<String, _>("checksum"), "archive_checksum": r.get::<Option<String>, _>("archive_checksum"), "created": r.get::<String, _>("created"), "modified": r.get::<String, _>("modified"), "added": r.get::<String, _>("added"),
            "original_filename": orig, "archive_serial_number": r.get::<Option<i64>, _>("archive_serial_number"), "correspondent": r.get::<Option<i64>, _>("correspondent_id"), "document_type": r.get::<Option<i64>, _>("document_type_id"),
            "storage_path": r.get::<Option<i64>, _>("storage_path_id"), "owner": r.get::<Option<i64>, _>("owner_id"), "page_count": r.get::<Option<i64>, _>("page_count"), "tags": tags}, "__exported_file_name__": fname});
        if let Some(a) = r.get::<Option<String>, _>("archive_filename") {
            let an = format!("files/{id:07}_archive.pdf");
            std::fs::copy(st.cfg.archive_dir().join(a), dir.join(&an))?;
            rec["__exported_archive_name__"] = an.into();
        }
        let tp = st.cfg.thumbs_dir().join(format!("{id:07}.webp"));
        if tp.exists() {
            let tn = format!("files/{id:07}_thumbnail.webp");
            std::fs::copy(tp, dir.join(&tn))?;
            rec["__exported_thumbnail_name__"] = tn.into();
        }
        m.push(rec);
        n += 1;
    }
    for r in crate::sql::query(
        "SELECT object_type, object_id, subject_type, subject_id, perm FROM object_perms",
    )
    .fetch_all(&st.pool)
    .await?
    {
        let kind: String = r.get("object_type");
        let codename = format!("{}_{kind}", r.get::<String, _>("perm"));
        let (Some(pk), Some(ct)) = (perm_pk.get(&codename), ct_pk.get(&kind)) else {
            continue;
        };
        let subject: String = r.get("subject_type");
        m.push(json!({"model": format!("guardian.{subject}objectpermission"), "pk": 0, "fields": {"permission": pk, "content_type": ct, "object_pk": r.get::<i64, _>("object_id").to_string(), subject.as_str(): r.get::<i64, _>("subject_id")}}));
    }
    for r in crate::sql::query("SELECT user_id, settings FROM ui_settings")
        .fetch_all(&st.pool)
        .await?
    {
        m.push(json!({"model": "documents.uisettings", "pk": r.get::<i64, _>("user_id"), "fields": {"user": r.get::<i64, _>("user_id"), "settings": serde_json::from_str::<Value>(&r.get::<String, _>("settings")).unwrap_or(json!({}))}}));
    }
    for r in crate::sql::query("SELECT * FROM notes")
        .fetch_all(&st.pool)
        .await?
    {
        m.push(json!({"model": "documents.note", "pk": r.get::<i64, _>("id"), "fields": {"note": r.get::<String, _>("note"), "created": r.get::<String, _>("created"), "document": r.get::<i64, _>("document_id"), "user": r.get::<Option<i64>, _>("user_id")}}));
    }
    for r in
        crate::sql::query("SELECT i.document_id, i.field_id, i.value FROM custom_field_instances i")
            .fetch_all(&st.pool)
            .await?
    {
        m.push(json!({"model": "documents.customfieldinstance", "pk": 0, "fields": {"document": r.get::<i64, _>("document_id"), "field": r.get::<i64, _>("field_id"), "value_text": r.get::<Option<String>, _>("value").and_then(|v| serde_json::from_str::<Value>(&v).ok())}}));
    }
    std::fs::write(dir.join("manifest.json"), serde_json::to_vec_pretty(&m)?)?;
    println!("exported {n} documents to {}", dir.display());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::config::Config;
    use std::sync::Arc;

    #[tokio::test]
    async fn imports_a_paperless_3_export() {
        let root = std::env::temp_dir().join(format!("wp-import-{}", uuid::Uuid::new_v4()));
        let (src, data) = (root.join("export"), root.join("data"));
        std::fs::create_dir_all(src.join("documents")).unwrap();
        let (v1, v2) = (
            b"first version text".to_vec(),
            b"second version text, newer".to_vec(),
        );
        std::fs::write(src.join("documents/1.txt"), &v1).unwrap();
        std::fs::write(src.join("documents/2.txt"), &v2).unwrap();
        let md5 = |b: &[u8]| crate::enc::hex(Md5::digest(b));
        let mut django_hash = [0u8; 32];
        pbkdf2::pbkdf2_hmac::<Sha256>(b"secret", b"salt", 1000, &mut django_hash);
        let django_hash = format!("pbkdf2_sha256$1000$salt${}", crate::enc::b64(django_hash));
        let manifest = json!([
            {"model": "contenttypes.contenttype", "pk": 7, "fields": {"app_label": "documents", "model": "document"}},
            {"model": "auth.permission", "pk": 41, "fields": {"codename": "view_document", "content_type": 7}},
            {"model": "auth.permission", "pk": 42, "fields": {"codename": "change_document", "content_type": 7}},
            {"model": "auth.group", "pk": 3, "fields": {"name": "staff", "permissions": [41]}},
            {"model": "auth.user", "pk": 5, "fields": {"username": "alice", "password": django_hash, "is_superuser": false, "is_staff": true, "is_active": true, "groups": [3], "user_permissions": [42], "date_joined": "2024-01-01T00:00:00Z"}},
            {"model": "auth.user", "pk": 6, "fields": {"username": "bob", "password": "x", "groups": [], "user_permissions": []}},
            {"model": "documents.tag", "pk": 11, "fields": {"name": "taxes", "color": "#ff0000", "match": "tax", "matching_algorithm": 1, "is_insensitive": true, "is_inbox_tag": false, "owner": 5}},
            {"model": "documents.correspondent", "pk": 12, "fields": {"name": "Finanzamt", "match": "", "matching_algorithm": 6, "is_insensitive": true, "owner": null}},
            {"model": "documents.customfield", "pk": 13, "fields": {"name": "Amount", "data_type": "monetary", "extra_data": null, "created": "2024-01-01T00:00:00Z"}},
            {"model": "documents.document", "pk": 100, "fields": {"title": "Tax return", "content": "old content", "mime_type": "text/plain", "checksum": md5(&v1), "created": "2023-05-04", "modified": "2024-02-02T00:00:00Z", "added": "2024-01-02T00:00:00Z",
                "original_filename": "return.txt", "correspondent": 12, "tags": [11], "owner": 5, "archive_serial_number": 77, "root_document": null, "deleted_at": null}, "__exported_file_name__": "documents/1.txt"},
            {"model": "documents.document", "pk": 101, "fields": {"title": "Tax return", "content": "newer content", "mime_type": "text/plain", "checksum": md5(&v2), "created": "2023-05-04", "original_filename": "return-v2.txt", "root_document": 100, "tags": []}, "__exported_file_name__": "documents/2.txt"},
            {"model": "documents.document", "pk": 102, "fields": {"title": "Trashed", "content": "", "mime_type": "text/plain", "checksum": md5(&v1), "created": "2023-05-04", "original_filename": "t.txt", "root_document": null, "deleted_at": "2024-03-03T00:00:00Z", "tags": []}, "__exported_file_name__": "documents/1.txt"},
            {"model": "documents.customfieldinstance", "pk": 1, "fields": {"document": 100, "field": 13, "value_monetary": "EUR12.00"}},
            {"model": "documents.note", "pk": 1, "fields": {"document": 100, "note": "remember", "created": "2024-01-03T00:00:00Z", "user": 5}},
            {"model": "guardian.userobjectpermission", "pk": 1, "fields": {"permission": 41, "content_type": 7, "object_pk": "100", "user": 6}},
            {"model": "documents.uisettings", "pk": 1, "fields": {"user": 5, "settings": {"theme": "dark"}}},
        ]);
        std::fs::write(src.join("manifest.json"), manifest.to_string()).unwrap();

        let mut cfg = Config::from_env().unwrap();
        cfg.data_dir = data.clone();
        cfg.media_root = root.join("media");
        for d in [cfg.originals_dir(), cfg.archive_dir(), cfg.thumbs_dir()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let pool = crate::db::connect(&cfg.db_path()).await.unwrap();
        let st = AppState {
            pool: pool.clone(),
            cfg: Arc::new(cfg),
            wake: Arc::new(tokio::sync::Notify::new()),
        };
        import(&st, &src, false).await.unwrap();

        let one = |q: &'static str| {
            let p = pool.clone();
            async move { crate::sql::scalar::<i64>(q).fetch_one(&p).await.unwrap() }
        };
        // the newer version is folded into its root: two live documents + one trashed, ids preserved
        assert_eq!(
            one("SELECT count(*) FROM documents WHERE deleted_at IS NULL").await,
            1
        );
        assert_eq!(
            one("SELECT count(*) FROM documents WHERE deleted_at IS NOT NULL").await,
            1
        );
        let (content, title, asn, file): (String, String, Option<i64>, String) = crate::sql::query_as(
            "SELECT content, title, archive_serial_number, filename FROM documents WHERE id = 100",
        )
        .fetch_one(&pool)
        .await
        .unwrap();
        assert_eq!(
            (content.as_str(), title.as_str(), asn),
            ("newer content", "Tax return", Some(77))
        );
        assert_eq!(
            std::fs::read(st.cfg.originals_dir().join(file)).unwrap(),
            v2
        );
        // permissions are resolved from pks to codenames, for groups and users
        let (gp,): (String,) = crate::sql::query_as("SELECT permissions FROM groups WHERE id = 3")
            .fetch_one(&pool)
            .await
            .unwrap();
        let (up,): (String,) = crate::sql::query_as("SELECT permissions FROM users WHERE id = 5")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert_eq!(
            (gp.as_str(), up.as_str()),
            (r#"["view_document"]"#, r#"["change_document"]"#)
        );
        // guardian object permission -> view grant for bob on document 100
        assert_eq!(one("SELECT count(*) FROM object_perms WHERE object_type='document' AND object_id=100 AND subject_id=6 AND perm='view'").await, 1);
        assert_eq!(
            one("SELECT count(*) FROM document_tags WHERE document_id=100 AND tag_id=11").await,
            1
        );
        assert_eq!(one("SELECT count(*) FROM notes").await, 1);
        assert_eq!(one("SELECT count(*) FROM custom_field_instances").await, 1);
        assert_eq!(
            one("SELECT count(*) FROM ui_settings WHERE user_id = 5").await,
            1
        );
        // Django password hashes work and are upgraded to argon2id on first login
        assert_eq!(
            crate::auth::authenticate_password(&pool, "alice", "secret")
                .await
                .unwrap(),
            Some(5)
        );
        let (h,): (String,) = crate::sql::query_as("SELECT password_hash FROM users WHERE id = 5")
            .fetch_one(&pool)
            .await
            .unwrap();
        assert!(h.starts_with("$argon2id$"));
        assert_eq!(
            crate::auth::authenticate_password(&pool, "alice", "wrong")
                .await
                .unwrap(),
            None
        );
        // imported documents are searchable
        assert_eq!(
            one("SELECT count(*) FROM documents_fts WHERE documents_fts MATCH 'newer'").await,
            1
        );

        // a corrupted file aborts the import unless forced
        std::fs::write(src.join("documents/1.txt"), b"tampered").unwrap();
        let pool2 = crate::db::connect(&root.join("data2/whitepaper.db"))
            .await
            .unwrap();
        let mut cfg2 = (*st.cfg).clone();
        cfg2.data_dir = root.join("data2");
        cfg2.media_root = root.join("media2");
        for d in [cfg2.originals_dir(), cfg2.archive_dir(), cfg2.thumbs_dir()] {
            std::fs::create_dir_all(d).unwrap();
        }
        let st2 = AppState {
            pool: pool2,
            cfg: Arc::new(cfg2),
            wake: Arc::new(tokio::sync::Notify::new()),
        };
        let err = import(&st2, &src, false).await.unwrap_err().to_string();
        assert!(err.contains("checksum mismatch"), "{err}");
        let _ = std::fs::remove_dir_all(&root);
    }
}
