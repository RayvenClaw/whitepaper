//! What is managed on the server, from the phone: every page is opened and used as a user would, and what the
//! server is asked to do is compared with what the web page asks for.
#[allow(dead_code)]
mod screen;
#[allow(dead_code)]
#[path = "../../core/tests/server/mod.rs"]
mod server;

use screen::{Screen, init};
use serde_json::{Value, json};
use server::Server;
use slint::{ComponentHandle, Model};
use whitepaper_app::{Page, Panel, Ui};
use whitepaper_mobile_core::util;

fn page(s: &Screen, name: &str) {
    s.pump(250);
    s.shot(name);
    s.narrow(name);
    s.stretched(name);
}

/// Wait until the server was asked for this; what was sent along.
fn asked(s: &Screen, srv: &Server, what: &str) -> Value {
    s.until(what, |_| srv.last(what).is_some());
    s.pump(60);
    srv.last(what).unwrap()
}

fn png() -> Vec<u8> {
    let img = image::RgbImage::from_fn(300, 400, |x, y| {
        let ink = (40..260).contains(&x) && y % 40 < 6 && y > 40;
        image::Rgb(if ink { [40, 40, 50] } else { [240, 238, 230] })
    });
    let mut b = vec![];
    image::DynamicImage::ImageRgb8(img)
        .write_to(&mut std::io::Cursor::new(&mut b), image::ImageFormat::Png)
        .unwrap();
    b
}

fn envelope(l: Value) -> Value {
    json!({"count": l.as_array().unwrap().len(), "next": null, "previous": null, "results": l})
}

#[test]
fn everything_the_web_page_manages() {
    let queue = init();
    let base = std::env::temp_dir().join(format!("wp-manage-{}", util::unique()));
    let dir = base.join("data");
    std::fs::create_dir_all(&dir).unwrap();
    let srv = Server::start();
    for (id, t) in [
        (1, "Electricity bill"),
        (2, "Passport"),
        (3, "Rental agreement"),
    ] {
        srv.add(id, t);
        let mut st = srv.state();
        let d = st.docs.get_mut(&id).unwrap();
        d["page_count"] = json!(4);
        d["notes"] = json!([{"id": 40 + id, "note": "Call them", "created": util::now(), "user": {"username": "eva"}}]);
    }
    {
        let mut st = srv.state();
        st.thumb = Some(png());
        st.fields = vec![
            json!({"id": 7, "name": "Due", "data_type": "date", "extra_data": {}, "document_count": 0}),
            json!({"id": 8, "name": "State", "data_type": "select", "extra_data": {"select_options": [{"id": "a", "label": "Open"}, {"id": "b", "label": "Paid"}]}}),
            json!({"id": 9, "name": "Number", "data_type": "integer", "extra_data": {}}),
        ];
        st.views = vec![
            json!({"id": 5, "name": "Bills", "filter_rules": [{"rule_type": 0, "value": "bill"}], "sort_field": "title", "sort_reverse": false, "user_can_change": true}),
        ];
        let a = &mut st.answers;
        let mut put = |k: &str, v: Value| {
            a.insert(k.into(), v);
        };
        put(
            "GET /api/ui_settings/",
            json!({"user": {"id": 1, "username": "eva", "is_superuser": true, "is_staff": true, "groups": []}, "permissions": [], "settings": {"saved_views": {"dashboard_views_visible_ids": []}, "keep": "me"}}),
        );
        put("POST /api/ui_settings/", json!({"success": true}));
        put(
            "GET /api/storage_paths/",
            envelope(json!([{"id": 3, "name": "House", "path": "{{ title }}"}])),
        );
        put(
            "GET /api/documents/1/suggestions/",
            json!({"tags": [2], "correspondents": [1], "document_types": [], "storage_paths": [3], "dates": ["2026-11-05"], "new_correspondent": "Maier Dach GmbH"}),
        );
        put(
            "GET /api/documents/1/crops/",
            json!({"page_count": 4, "pages": [
            {"page": 2, "corners": [[0.1, 0.1], [0.9, 0.1], [0.9, 0.9], [0.1, 0.9]], "state": "suggested"},
            {"page": 3, "corners": [[0.0, 0.1], [1.0, 0.1], [1.0, 1.0], [0.0, 1.0]], "state": "applied"}]}),
        );
        put("POST /api/documents/1/crops/", json!({"task_id": null}));
        put(
            "GET /api/documents/1/looks/",
            json!({"page_count": 4, "pictures": [1, 3], "pages": [{"page": 3, "look": "gray"}]}),
        );
        put("POST /api/documents/1/looks/", json!({"task_id": null}));
        put("GET /api/documents/next_asn/", json!(17));
        for op in ["rotate", "reprocess", "merge"] {
            put(
                &format!("POST /api/documents/{op}/"),
                json!({"result": "OK"}),
            );
        }
        put(
            "GET /api/share_links/",
            envelope(
                json!([{"id": 4, "slug": "abc", "created": util::now(), "expiration": null, "document": 1, "document_title": "Electricity bill", "file_version": "archive"}]),
            ),
        );
        put(
            "POST /api/share_links/",
            json!({"id": 6, "slug": "new", "document": 1}),
        );
        put("DELETE /api/share_links/4/", Value::Null);
        put(
            "GET /api/groups/",
            envelope(json!([{"id": 2, "name": "Family", "permissions": ["view_document"]}])),
        );
        put(
            "GET /api/users/",
            envelope(json!([
            {"id": 1, "username": "eva", "first_name": "Eva", "last_name": "Example", "is_superuser": true, "is_staff": true, "is_active": true, "groups": [], "user_permissions": []},
            {"id": 5, "username": "tom", "first_name": "", "last_name": "", "is_superuser": false, "is_staff": false, "is_active": true, "is_mfa_enabled": true, "groups": [2], "user_permissions": ["view_tag"]}])),
        );
        put("POST /api/users/", json!({"id": 6}));
        put("PATCH /api/users/5/", json!({"id": 5}));
        put("PATCH /api/groups/2/", json!({"id": 2}));
        put(
            "GET /api/statistics/",
            json!({"documents_total": 3, "documents_inbox": 1, "character_count": 12000, "tag_count": 2, "correspondent_count": 1, "document_type_count": 1, "document_file_type_counts": [{"mime_type": "application/pdf", "mime_type_count": 3}]}),
        );
        put(
            "GET /api/status/",
            json!({"pngx_version": "3.6.0", "whitepaper_version": "1.0.0", "storage": {"total": 1000000000000u64, "available": 50000000000u64}, "database": {"status": "OK", "error": null, "url": "/data/db.sqlite3", "migration_status": {"latest_migration": "20"}}, "tasks": {"classifier_last_trained": null}}),
        );
        put(
            "GET /api/tasks/status_counts/",
            json!({"all": 3, "needs_attention": 1, "in_progress": 0, "completed": 2}),
        );
        put("POST /api/tasks/acknowledge/", json!({"result": 1}));
        let config = json!({"id": 1, "app_title": null, "mode": null, "language": null, "filename_format": null, "empty_trash_delay": null, "consumer_recursive": null, "consumer_subdirs_as_tags": null, "ocr_languages": ["deu", "eng"],
            "environment": {"mode": "skip", "language": "deu+eng", "filename_format": null, "empty_trash_delay": 30, "consumer_recursive": false, "consumer_subdirs_as_tags": false, "consumption_dir": "/consume"}});
        put("GET /api/config/1/", config.clone());
        put("PATCH /api/config/1/", config);
        put(
            "POST /api/storage_paths/test/",
            json!("2024/Electricity bill.pdf"),
        );
        put(
            "GET /api/backup/",
            json!({"settings": {"schedule": {"enabled": true, "time": "02:30", "weekdays": []}, "local": {"enabled": true, "dir": "/data/backups", "keep_last": 7, "include_thumbnails": false},
            "pbs": {"enabled": false, "repository": "", "namespace": "", "backup_id": "whitepaper", "fingerprint": "", "encrypt": false, "change_detection": true, "prune": {"enabled": false, "keep_last": 3, "keep_daily": 7, "keep_weekly": 4, "keep_monthly": 6, "keep_yearly": 1}}},
            "secrets": {"pbs_password_set": false, "local_passphrase_set": true}, "pbs_key": {"exists": false}, "pbs_client": "proxmox-backup-client 4.1", "running": false}),
        );
        put("PATCH /api/backup/", json!({}));
        put(
            "GET /api/backup/runs/",
            json!([{"id": 1, "started": util::now(), "finished": util::now(), "trigger": "schedule", "status": "success", "error": null, "targets": [{"target": "local", "ok": true, "file": "whitepaper-backup-1.tar.zst", "size": 1234567, "verified": true}]}]),
        );
        put(
            "GET /api/backup/local/",
            json!([{"name": "whitepaper-backup-1.tar.zst", "size": 1234567, "modified": util::now(), "encrypted": false}]),
        );
        put("POST /api/backup/run/", json!({"started": true}));
        put(
            "POST /api/backup/local/whitepaper-backup-1.tar.zst/verify/",
            json!({"ok": true, "problems": [], "files_checked": 9, "documents": 3}),
        );
        put(
            "GET /api/import/",
            json!({"state": "empty", "name": "", "size": 0, "received": 0, "step": "", "done": 0, "total": 0, "summary": null, "report": null, "error": null}),
        );
        put(
            "GET /api/profile/",
            json!({"email": "eva@example.org", "first_name": "Eva", "last_name": "Example", "is_mfa_enabled": false}),
        );
        put("PATCH /api/profile/", json!({}));
        put(
            "GET /api/profile/totp/",
            json!({"secret": "ABCDEFGHIJKLMNOPQRSTUVWXYZ234567", "url": "otpauth://totp/x", "qr_svg": "<svg/>"}),
        );
        put(
            "POST /api/profile/totp/",
            json!({"success": true, "recovery_codes": ["aaaa-1111", "bbbb-2222"]}),
        );
        put(
            "GET /api/profile/sessions/",
            json!([{"id": "s1", "created": util::now(), "last_used": util::now(), "user_agent": "Mozilla Firefox/140", "ip": "192.168.1.9", "current": false}]),
        );
        put("DELETE /api/profile/sessions/s1/", Value::Null);
        put(
            "GET /api/profile/phones/",
            json!({"address": null, "key": "00", "code": "ABCD-EFGH-IJKL-MNOP-QRST", "phones": [{"id": "p1", "name": "Pixel", "key": "aa", "created": util::now(), "last_used": util::now(), "approved": true}]}),
        );
        put("POST /api/profile/generate_auth_token/", json!("tok"));
    }

    let s = Screen::start(&queue, &dir);
    let ui = || s.ctl.app.global::<Ui>();
    let panel = || s.ctl.app.global::<Panel>();
    s.write("Server address", &srv.url);
    s.write("User name", "eva");
    s.write("Password", "right");
    s.tap("Sign in");
    s.tap("Continue");
    s.write("Two-factor code", "123456");
    s.tap("Sign in");
    s.tap("Continue");
    s.wait("3 Documents");
    s.until("sync done", |s| !s.engine.progress().running);

    // ---- labels ----
    s.tap("Settings");
    page(&s, "m01-settings");
    s.scroll_tap("Manage");
    page(&s, "m02-manage");
    s.tap("Tags");
    s.wait("Tax");
    page(&s, "m03-tags");
    s.write("Search", "inb");
    s.until("filtered", |s| s.has("Inbox") && !s.has("Tax"));
    s.tap("New tag");
    s.wait("Inbox tag");
    page(&s, "m04-tag");
    s.tap("Save");
    s.wait("It needs a name.");
    s.write("Name", "Insurance");
    s.tap("#33a02c");
    s.write("Text to look for in new documents", "policy");
    s.tap("Save");
    let b = asked(&s, &srv, "POST /api/tags/");
    assert_eq!(
        b,
        json!({"name": "Insurance", "color": "#33a02c", "is_inbox_tag": false, "matching_algorithm": 1, "match": "policy", "is_insensitive": true})
    );
    s.until("listed at once", |s| {
        s.engine
            .store()
            .unwrap()
            .entities("tags")
            .unwrap()
            .iter()
            .any(|t| t.name == "Insurance")
    });
    s.ctl.back();
    // correspondents are found without a rule
    s.tap("Correspondents");
    s.tap("New correspondent");
    s.wait("Found by its name in the text, and by what the documents that have it already have in common.");
    page(&s, "m04b-correspondent");
    s.write("Name", "Huber Bau");
    srv.state().answers.insert(
        "POST /api/correspondents/".into(),
        json!({"id": 21, "name": "Huber Bau", "matching_algorithm": 6, "match": ""}),
    );
    s.tap("Save");
    let b = asked(&s, &srv, "POST /api/correspondents/");
    assert_eq!(
        b,
        json!({"name": "Huber Bau", "matching_algorithm": 6, "match": "", "is_insensitive": true})
    );
    s.wait("Huber Bau");
    s.wait("found by itself");
    s.ctl.back();
    // a selection with options
    s.tap("Custom fields");
    s.wait("Due");
    page(&s, "m05-fields");
    s.tap("New custom field");
    s.write("Name", "Mood");
    s.tap("Type");
    s.pump(100);
    s.shot("m06-type");
    s.tap("Selection");
    s.write("Option 1", "good");
    s.tap("Add option");
    s.write("Option 2", "bad");
    page(&s, "m07-field");
    srv.state().answers.insert(
        "POST /api/custom_fields/".into(),
        json!({"id": 12, "name": "Mood", "data_type": "select"}),
    );
    s.tap("Save");
    let b = asked(&s, &srv, "POST /api/custom_fields/");
    assert_eq!(
        b,
        json!({"name": "Mood", "data_type": "select", "extra_data": {"select_options": [{"label": "good"}, {"label": "bad"}]}})
    );
    s.wait("Mood");
    // leaving with changes asks
    s.tap("New custom field");
    s.write("Name", "Half");
    s.ctl.back();
    s.wait("Discard your changes?");
    s.tap("Discard");
    s.ctl.back();
    // a view on the start page, without losing what else is set there
    s.tap("Saved views");
    s.tap("Bills");
    s.wait("On the start page");
    page(&s, "m08-view");
    s.tap("On the start page");
    let b = asked(&s, &srv, "POST /api/ui_settings/");
    assert_eq!(
        b["settings"]["saved_views"]["dashboard_views_visible_ids"],
        json!([5])
    );
    assert_eq!(b["settings"]["keep"], "me");
    s.ctl.back();
    s.ctl.back();
    s.tap("Share links");
    s.wait("/share/abc");
    page(&s, "m09-links");
    s.tap("Revoke");
    s.wait("Revoke this link?");
    s.tap("Revoke");
    asked(&s, &srv, "DELETE /api/share_links/4/");
    for _ in 0..3 {
        s.ctl.back();
        s.pump(50);
    }
    assert_eq!(ui().get_page(), Page::Home);

    // ---- one document ----
    s.tap("Documents");
    s.tap("Electricity bill");
    s.wait("Page 2 does not seem to fit the paper.");
    s.tap("Details");
    s.wait("Take over Tag: Tax");
    page(&s, "m10-details");
    s.wait("3 of 3");
    s.tap("Take over Tag: Tax");
    let b = asked(&s, &srv, "POST /api/documents/bulk_edit/");
    assert_eq!(b["parameters"]["add_tags"], json!([2]));
    s.until("taken", |s| !s.has("Take over Tag: Tax"));
    // a sender nobody has made yet
    srv.state().answers.insert(
        "POST /api/correspondents/".into(),
        json!({"id": 22, "name": "Maier Dach GmbH", "matching_algorithm": 1, "match": ""}),
    );
    s.tap("Take over New correspondent: Maier Dach GmbH");
    let b = asked(&s, &srv, "POST /api/correspondents/");
    assert_eq!(b, json!({"name": "Maier Dach GmbH"}));
    s.until("chosen", |_| {
        srv.last("PATCH /api/documents/1/")
            .is_some_and(|b| b["correspondent"] == 22)
    });
    s.until("taken", |s| !s.has("Take over New correspondent"));
    s.tap("Previous document");
    s.wait("2 of 3");
    s.tap("Next document");
    s.wait("3 of 3");
    s.wait("Page 2 does not seem");
    s.tap("Look at it");
    s.until("pictures", |s| {
        s.has("Page after cutting") && !s.has("Page after cutting, loading")
    });
    page(&s, "m11-proposal");
    s.scroll_tap("Cut to fit");
    let b = asked(&s, &srv, "POST /api/documents/1/crops/");
    assert_eq!(b["pages"][0]["page"], 2);
    assert_eq!(b["pages"][0]["corners"][0], json!([0.1, 0.1]));
    s.until("back", |s| {
        s.ctl.app.global::<Ui>().get_page() == Page::Document
    });
    // everything else
    s.tap("More");
    s.wait("Similar documents");
    page(&s, "m12-more");
    s.tap("Turn left");
    s.wait("Turn all pages?");
    s.tap("Turn");
    assert_eq!(
        asked(&s, &srv, "POST /api/documents/rotate/"),
        json!({"documents": [1], "degrees": 270})
    );
    s.wait("The server is working on this document…");
    s.tap("More");
    s.scroll_tap("Cut to the paper");
    s.wait("Page 3");
    page(&s, "m13-cut");
    s.tap("Page 3");
    s.until("corners", |_| ui().get_corner_photo().size().width > 0);
    page(&s, "m14-corners");
    s.tap("Whole page");
    s.tap("Cut");
    s.until("whole again", |_| {
        srv.last("POST /api/documents/1/crops/")
            .is_some_and(|b| b["pages"][0]["page"] == 3)
    });
    assert!(srv.last("POST /api/documents/1/crops/").unwrap()["pages"][0]["corners"].is_null());
    s.until("back", |s| {
        s.ctl.app.global::<Panel>().get_title() == "Document"
    });
    s.scroll_tap("Clean up scan");
    s.wait("Black and white");
    s.until("picture", |s| {
        s.has("The page") && !s.has("The page, loading")
    });
    page(&s, "m15-clean");
    s.tap("Grey");
    s.scroll_tap("Smooth out creases and folds");
    s.until("asked for without creases", |_| {
        srv.hits("look=gray&smooth=1") > 0
    });
    s.until("picture", |s| {
        s.has("The page") && !s.has("The page, loading")
    });
    page(&s, "m15-smooth");
    s.scroll_tap("Only this page");
    assert_eq!(
        asked(&s, &srv, "POST /api/documents/1/looks/"),
        json!({"look": "gray", "smooth": true, "pages": [1]})
    );
    s.ctl.back();
    // pages: nonsense is refused here, sense is asked about
    let write = |field: &str, t: &str| {
        s.settle();
        for _ in 0..10 {
            if s.find(field).is_some() {
                break;
            }
            s.drag((206.0, 640.0), (206.0, 400.0));
            // until it stands still: a tap before that only stops it
            s.pump(700);
        }
        s.write(field, t);
    };
    write("Pages to delete", "9");
    s.scroll_tap("Delete pages");
    s.until("told", |_| {
        panel().get_problem().starts_with("Enter pages like")
    });
    write("Pages to delete", "2, 4");
    s.scroll_tap("Delete pages");
    s.wait("Delete 2 pages for good?");
    s.tap("Delete");
    s.until("deleted", |_| {
        srv.last("POST /api/documents/bulk_edit/")
            .is_some_and(|b| b["method"] == "delete_pages")
    });
    assert_eq!(
        srv.last("POST /api/documents/bulk_edit/").unwrap()["parameters"],
        json!({"pages": [2, 4]})
    );
    s.until("back", |s| {
        s.ctl.app.global::<Ui>().get_page() == Page::Document
    });
    // a link for somebody else goes to another app
    s.tap("More");
    s.tap("Share link");
    s.wait("Create link");
    page(&s, "m16-share");
    s.tap("Create link");
    let b = asked(&s, &srv, "POST /api/share_links/");
    assert_eq!(
        (&b["document"], &b["file_version"]),
        (&json!(1), &json!("archive"))
    );
    assert!(b["expiration"].as_str().unwrap() > util::now().as_str());
    s.until("handed over", |s| {
        s.phone
            .sent
            .lock()
            .unwrap()
            .iter()
            .any(|t| t.ends_with("/share/new"))
    });
    s.ctl.back();
    s.tap("Permissions");
    s.wait("Family (group)");
    page(&s, "m17-permissions");
    s.tap("Change");
    s.tap("Save");
    s.until("saved", |_| {
        srv.last("PATCH /api/documents/1/")
            .is_some_and(|b| b["set_permissions"].is_object())
    });
    s.until("back", |s| {
        s.ctl.app.global::<Panel>().get_title() == "Document"
    });
    s.ctl.back();
    // a note goes
    s.tap("Notes");
    srv.state()
        .answers
        .insert("DELETE /api/documents/1/notes/".into(), json!([]));
    s.tap("Delete note");
    s.wait("Delete this note?");
    s.tap("Delete");
    asked(&s, &srv, "DELETE /api/documents/1/notes/?id=41");

    // ---- editing what only the web page could ----
    s.tap("Edit");
    s.wait("Archive serial number");
    page(&s, "m18-edit");
    s.scroll_tap("Next free serial number");
    s.until("17", |s| {
        s.find("Archive serial number")
            .is_some_and(|e| e.accessible_value().is_some_and(|v| v == "17"))
    });
    s.scroll_tap("Storage path");
    s.tap("House");
    s.scroll_tap("Add a custom field");
    s.tap("State");
    s.scroll_tap("State");
    s.tap("Paid");
    s.scroll_tap("Add a custom field");
    s.tap("Number");
    write("Number", "x");
    s.tap("Save");
    s.until("refused", |_| {
        ui().get_edit_error().contains("must be a whole number")
    });
    write("Number", "12");
    s.tap("Save");
    s.until("sent", |_| {
        srv.last("PATCH /api/documents/1/")
            .is_some_and(|b| b["custom_fields"].is_array())
    });
    let b = srv.last("PATCH /api/documents/1/").unwrap();
    assert_eq!(
        b,
        json!({"archive_serial_number": 17, "storage_path": 3, "custom_fields": [{"field": 8, "value": "b"}, {"field": 9, "value": 12}]})
    );
    s.tap("Details");
    s.wait("State: Paid");
    s.ctl.back();

    // ---- several at once ----
    s.tap("Select documents");
    s.tap("Electricity bill");
    s.tap("Passport");
    s.wait("2 selected");
    page(&s, "m19-ticked");
    s.tap("Actions");
    s.wait("Add tags");
    page(&s, "m20-bulk");
    srv.state().answers.insert(
        "POST /api/documents/bulk_edit/".into(),
        json!({"result": "OK", "affected_documents": [2]}),
    );
    s.tap("Fill in what is missing");
    let b = asked(&s, &srv, "POST /api/documents/bulk_edit/");
    assert_eq!(b["method"], "fill_in");
    s.wait("1 document got something new.");
    srv.state().answers.remove("POST /api/documents/bulk_edit/");
    s.tap("Select documents");
    s.tap("Electricity bill");
    s.tap("Passport");
    s.wait("2 selected");
    s.tap("Actions");
    s.wait("Add tags");
    s.tap("Set or remove a custom field");
    s.wait("Set value");
    s.tap("Field");
    s.tap("Number");
    s.write("Value", "5");
    page(&s, "m21-bulk-field");
    s.tap("Set value");
    s.until("sent", |_| srv.last("PATCH /api/documents/2/").is_some());
    assert_eq!(
        srv.last("PATCH /api/documents/2/").unwrap()["custom_fields"],
        json!([{"field": 9, "value": 5}])
    );
    s.until("kept what was there", |_| {
        srv.last("PATCH /api/documents/1/").unwrap()["custom_fields"]
            == json!([{"field": 8, "value": "b"}, {"field": 9, "value": 5}])
    });
    s.tap("Select documents");
    s.tap("All");
    s.wait("3 selected");
    s.tap("Actions");
    s.tap("Merge");
    s.wait("2. ");
    page(&s, "m22-merge");
    s.tap(
        &s.labels()
            .into_iter()
            .find(|l| l.starts_with("2. "))
            .unwrap(),
    );
    s.tap("Merge");
    let b = asked(&s, &srv, "POST /api/documents/merge/");
    assert_eq!(
        (
            b["documents"].as_array().unwrap().len(),
            &b["delete_originals"]
        ),
        (3, &json!(false))
    );
    s.until("back in the list", |_| ui().get_page() == Page::Documents);

    // ---- filters, orders and views ----
    s.tap("Filter");
    s.pump(300);
    s.scroll_tap("Custom field");
    s.wait("Condition");
    s.tap("Field");
    s.tap("Number");
    s.tap("Condition");
    s.tap("is at least");
    // another field takes away what was typed for this one
    s.write("Value", "99");
    s.tap("Field");
    s.tap("Number");
    s.until("empty again", |s| {
        s.find("Value")
            .is_some_and(|e| e.accessible_value().is_some_and(|v| v.is_empty()))
    });
    s.tap("Condition");
    s.tap("is at least");
    s.write("Value", "5");
    page(&s, "m23-condition");
    s.tap("Apply");
    s.pump(300);
    s.wait("2 documents");
    assert_eq!(ui().get_filter_field(), "Number is at least 5");
    page(&s, "m24-filter");
    s.scroll_tap("Save as a view…");
    s.write("Name", "High numbers");
    srv.state().answers.insert(
        "POST /api/saved_views/".into(),
        json!({"id": 30, "name": "High numbers", "filter_rules": []}),
    );
    s.tap("Save");
    let b = asked(&s, &srv, "POST /api/saved_views/");
    assert_eq!(
        b["filter_rules"],
        json!([{"rule_type": 42, "value": "[9,\"gte\",5]"}])
    );
    assert_eq!(
        (&b["sort_field"], &b["sort_reverse"]),
        (&json!("created"), &json!(true))
    );
    s.tap("Filter");
    s.tap("Clear all filters");
    s.tap("Done");

    // a view that is open gets the conditions put on top of it
    ui().invoke_toggle_view(5);
    s.until("the view", |_| ui().get_view_id() == 5);
    ui().invoke_set_filter_inbox(true);
    s.until("a condition on top", |_| ui().get_filters() == 1);
    let rules = json!([{"rule_type": 0, "value": "bill"}, {"rule_type": 5, "value": "true"}]);
    srv.state().answers.insert(
        "PATCH /api/saved_views/5/".into(),
        json!({"id": 5, "name": "Bills", "filter_rules": rules, "sort_field": "title", "sort_reverse": false, "user_can_change": true}),
    );
    s.tap("Filter");
    s.pump(300);
    s.scroll_tap("Save as a view…");
    s.wait("Save as a new view");
    page(&s, "m24-change-view");
    s.tap("Change “Bills”");
    let b = asked(&s, &srv, "PATCH /api/saved_views/5/");
    assert_eq!((&b["name"], &b["filter_rules"]), (&json!("Bills"), &rules));
    assert_eq!(
        (&b["sort_field"], &b["sort_reverse"]),
        (&json!("title"), &json!(false)),
        "the order of the view stays"
    );
    s.until("its conditions are the view's", |_| {
        ui().get_filters() == 0 && ui().get_view_id() == 5
    });
    ui().invoke_toggle_view(0);
    s.until("all documents", |_| ui().get_view_id() == 0);

    s.tap("Sort");
    s.pump(300);
    page(&s, "m25-sort");
    s.tap("Sort by Changed");
    assert_eq!(ui().get_order_name(), "Changed");
    // a search that means more than its words is the server's to answer
    ui().set_query("title:passport".into());
    ui().invoke_query_changed("title:passport".into());
    s.until("asked the server", |_| {
        srv.hits("query=title%3Apassport") > 0
    });
    ui().set_query("pass".into());
    ui().invoke_query_changed("pass".into());
    s.wait("Search for passport");
    page(&s, "m26-words");
    s.tap("Search for passport");
    s.wait("1 document");
    assert_eq!(ui().get_query(), "passport");
    s.ctl.back();
    s.ctl.back();

    // ---- administration ----
    s.tap("Settings");
    s.tap("Tasks");
    s.wait("Failed");
    page(&s, "m27-tasks");
    s.ctl.back();
    s.tap("Administration");
    s.wait("Users and groups");
    page(&s, "m28-administration");
    s.tap("Users and groups");
    s.wait("tom");
    page(&s, "m29-users");
    s.tap("New user");
    s.write("Username", "ann");
    s.tap("Save");
    s.wait("A new user needs a password.");
    s.write("Password", "long enough");
    s.tap("Choose a set");
    s.tap("Read only");
    s.scroll_tap("Family");
    page(&s, "m30-user");
    s.scroll_tap("Individual permissions");
    s.wait("Add documents");
    page(&s, "m31-permissions");
    s.tap("Add documents");
    s.ctl.back();
    s.tap("Save");
    let b = asked(&s, &srv, "POST /api/users/");
    assert_eq!(
        (
            &b["username"],
            &b["password"],
            &b["groups"],
            &b["is_active"]
        ),
        (
            &json!("ann"),
            &json!("long enough"),
            &json!([2]),
            &json!(true)
        )
    );
    let perms: Vec<&str> = b["user_permissions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| p.as_str().unwrap())
        .collect();
    assert!(
        perms.contains(&"add_document")
            && perms.contains(&"view_tag")
            && !perms.contains(&"delete_tag"),
        "{perms:?}"
    );
    let users = |_: &Screen| panel().get_title() == "Users and groups" && !panel().get_loading();
    s.until("back at the users", users);
    // the name alone also stands beside the group
    s.scroll_tap("User · two-factor");
    s.write("Username", "thomas");
    s.tap("Save");
    // and nothing that somebody else may have changed meanwhile
    assert_eq!(
        asked(&s, &srv, "PATCH /api/users/5/"),
        json!({"username": "thomas"})
    );
    s.until("back at the users", users);
    s.scroll_tap("Family");
    s.write("Name", "Household");
    s.tap("Save");
    assert_eq!(
        asked(&s, &srv, "PATCH /api/groups/2/"),
        json!({"name": "Household", "permissions": ["view_document"]})
    );
    s.until("back at the users", users);
    // whoever does not wait for a slow server is not taken anywhere by its answer
    for way in ["about to leave", "left", "elsewhere"] {
        s.scroll_tap("Family");
        s.write("Name", "Relatives");
        let slow = srv.state();
        s.tap("Save");
        s.ctl.back();
        s.wait("Discard your changes?");
        if way != "about to leave" {
            s.tap("Discard");
        }
        if way == "elsewhere" {
            for _ in 0..3 {
                s.ctl.back();
            }
            assert_eq!(ui().get_page(), Page::Home);
            s.tap("Add");
            s.tap("Write a memo");
        }
        drop(slow);
        s.until("saved all the same", |_| ui().get_toast() == "Saved.");
        s.until("answered", |s| s.quiet());
        assert!(!ui().get_dialog_open(), "{way}: nothing to decide any more");
        if way != "elsewhere" {
            s.until("at the users", users);
        }
    }
    assert_eq!(ui().get_page(), Page::Memo);
    s.ctl.back();
    s.tap("Settings");
    s.tap("Administration");
    // the server's backup
    s.tap("Server backup");
    s.wait("Back up now");
    page(&s, "m32-backup");
    s.tap("Back up now");
    assert_eq!(asked(&s, &srv, "POST /api/backup/run/"), json!({}));
    s.until("ready", |_| !panel().get_loading());
    s.scroll_tap("Verify");
    s.until("verified", |_| {
        ui().get_toast() == "Verified: 9 files, 3 documents."
    });
    s.scroll_tap("Save on this phone");
    s.until("fetched", |_| {
        srv.hits("GET /api/backup/local/whitepaper-backup-1.tar.zst/download/") > 0
    });
    for _ in 0..4 {
        s.drag((206.0, 300.0), (206.0, 700.0));
    }
    s.pump(400);
    s.tap("Settings");
    s.wait("Run automatically");
    page(&s, "m33-backup-settings");
    s.scroll_tap("Sun");
    write("Keep the newest", "9");
    s.tap("Save");
    let b = asked(&s, &srv, "PATCH /api/backup/");
    assert_eq!(
        b["settings"]["schedule"],
        json!({"enabled": true, "time": "02:30", "weekdays": [0, 1, 2, 3, 4, 5]})
    );
    assert_eq!(
        b["settings"]["local"],
        json!({"enabled": true, "dir": "/data/backups", "keep_last": 9, "include_thumbnails": false})
    );
    assert_eq!(b["settings"]["pbs"]["prune"]["keep_daily"], 7);
    assert_eq!(b["secrets"], json!({}));
    s.until("back", |_| panel().get_title() == "Server backup");
    s.ctl.back();
    // its settings
    s.tap("Server settings");
    s.wait("Reading text (OCR)");
    page(&s, "m34-config");
    s.tap("Read");
    s.tap("Never");
    assert_eq!(
        asked(&s, &srv, "PATCH /api/config/1/"),
        json!({"mode": "off"})
    );
    s.until("ready", |_| !panel().get_loading());
    s.scroll_tap("English");
    s.until("language", |_| {
        srv.last("PATCH /api/config/1/").unwrap() == json!({"language": "deu"})
    });
    s.until("ready", |_| !panel().get_loading());
    s.ctl.back();
    s.tap("State and numbers");
    s.wait("The storage is almost full.");
    page(&s, "m35-state");
    s.ctl.back();
    // moving in: the file is sent in parts, then the server looks at it
    std::fs::write(base.join("export.zip"), vec![7u8; 5000]).unwrap();
    s.tap("Import from paperless-ngx");
    s.wait("Choose ZIP file");
    page(&s, "m36-import");
    {
        let mut st = srv.state();
        let ready = json!({"state": "ready", "name": "export.zip", "size": 5000, "received": 5000, "step": "", "done": 0, "total": 0, "error": null, "report": null,
            "summary": {"documents": 12, "already_here": 2, "tags": 3, "correspondents": 1, "document_types": 0, "storage_paths": 0, "custom_fields": 1, "saved_views": 2, "new_users": ["tim"], "kept_users": [], "not_imported": {"mail rules": 1}, "problems": ["0000004.pdf is missing"]}});
        st.answers.insert("PUT /api/import/upload/".into(), ready);
        st.answers
            .insert("POST /api/import/run/".into(), Value::Null);
    }
    s.scroll_tap("Choose ZIP file");
    s.until("sent", |_| {
        srv.hits("PUT /api/import/upload/?name=export.zip&size=5000&offset=0") == 1
    });
    let done = srv.state().answers["PUT /api/import/upload/"].clone();
    srv.state().answers.insert("GET /api/import/".into(), done);
    s.tap("Read again");
    s.wait("10 new documents, 2 documents already here");
    page(&s, "m37-import-ready");
    s.scroll_tap("Import anyway");
    s.scroll_tap("Import");
    assert_eq!(
        asked(&s, &srv, "POST /api/import/run/"),
        json!({"force": true})
    );
    s.ctl.back();
    s.ctl.back();

    // ---- the account ----
    s.tap("Account");
    s.wait("First name");
    page(&s, "m38-account");
    s.tap("Password");
    s.write("Current password", "right");
    s.write("New password", "something new");
    s.write("Repeat new password", "something else");
    s.tap("Change password");
    s.wait("The new passwords do not match.");
    s.write("Repeat new password", "something new");
    s.tap("Change password");
    assert_eq!(
        asked(&s, &srv, "PATCH /api/profile/"),
        json!({"password": "something new", "current_password": "right"})
    );
    s.tap("Two-factor authentication");
    s.wait("6-digit code");
    page(&s, "m39-totp");
    s.write("6-digit code", "123456");
    s.tap("Turn on");
    s.wait("aaaa-1111");
    assert_eq!(
        srv.last("POST /api/profile/totp/").unwrap()["code"],
        "123456"
    );
    s.tap("I saved them");
    s.tap("Browsers");
    s.wait("Firefox");
    page(&s, "m40-browsers");
    s.tap("Sign out");
    asked(&s, &srv, "DELETE /api/profile/sessions/s1/");
    // a page that is read again leads on meanwhile
    s.until("ready", |_| !panel().get_loading());
    let slow = srv.state();
    s.ctl.back();
    s.tap("Phones");
    assert_eq!(panel().get_title(), "Phones");
    drop(slow);
    s.wait("Pixel");
    page(&s, "m41-phones");
    s.ctl.back();
    s.tap("API token");
    s.tap("Generate new token");
    s.wait("Make a new token?");
    s.tap("Generate");
    asked(&s, &srv, "POST /api/profile/generate_auth_token/");
    s.wait("tok");
    s.ctl.back();
    s.ctl.back();

    // ---- taste ----
    s.scroll_tap("Colour, dates and habits");
    s.wait("Accent colour");
    page(&s, "m42-taste");
    s.tap("Blue");
    s.tap("Dates");
    s.tap("31.12.2026");
    s.scroll_tap("After opening the app");
    s.tap("Inbox");
    page(&s, "m43-blue");
    s.ctl.back();
    s.scroll_tap("Lists and start page");
    s.scroll_tap("More facts");
    s.wait("Serial number");
    page(&s, "m44-facts");
    s.tap("Pages");
    s.tap("Number");
    s.ctl.back();
    s.scroll_tap("Order and length");
    s.wait("4. Recently added");
    s.tap("4. Recently added");
    s.wait("3. Recently added");
    page(&s, "m45-home");
    s.ctl.back();
    s.ctl.back();
    s.ctl.back();
    s.tap("Documents");
    s.wait("4 pages · Number: 5");
    page(&s, "m46-list");
    assert!(ui().get_docs().iter().any(|d| d.date == "15.03.2024"));
    drop(s);
    let s = Screen::start(&queue, &dir);
    s.until("the first page is the one chosen", |s| {
        s.ctl.app.global::<Ui>().get_page() == Page::Inbox
    });
    util::write_dates(0, false);
    let _ = std::fs::remove_dir_all(&base);
}
