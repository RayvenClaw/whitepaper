//! `export`: writes a bundle in the format of paperless-ngx's exporter (manifest.json + files).
//! Reading such bundles is in `import.rs`.
use crate::state::AppState;
use anyhow::Result;
use serde_json::{Value, json};
use std::path::Path;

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
        let crops = crate::crops::export(&st.pool, id).await?;
        if crops != json!([]) {
            rec["__whitepaper_crops__"] = crops;
        }
        let looks = crate::looks::export(&st.pool, id).await?;
        if looks != json!([]) {
            rec["__whitepaper_looks__"] = looks;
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
