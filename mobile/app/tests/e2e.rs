//! The screens against a real whitepaper server; skipped unless WHITEPAPER_E2E_URL is set (user admin, password
//! WHITEPAPER_E2E_PASSWORD, an archive nobody needs any more). What manage.rs shows is that the app asks for the right
//! things; this shows that the server does them.
#[allow(dead_code)]
#[path = "../../core/tests/key/mod.rs"]
mod key;
#[allow(dead_code)]
mod screen;

use screen::{Screen, init};
use serde_json::{Value, json};
use slint::{ComponentHandle, Model};
use whitepaper_app::{Page, Panel, Ui};
use whitepaper_mobile_core::{
    compose::{Look, Memo},
    store::Filter,
    util,
};

/// A sheet of paper with words on it, lying crooked on a dark table.
fn photo() -> Vec<u8> {
    let sheet = image::RgbImage::from_fn(1240, 1754, |x, y| {
        let ink = (140..1100).contains(&x) && y > 200 && y < 1500 && y % 60 < 9 && x % 47 > 9;
        image::Rgb(if ink { [30, 30, 36] } else { [238, 236, 228] })
    });
    let p = imageproc::geometric_transformations::Projection::from_control_points(
        [(0.0, 0.0), (1239.0, 0.0), (1239.0, 1753.0), (0.0, 1753.0)],
        [
            (330.0, 260.0),
            (1500.0, 340.0),
            (1420.0, 1950.0),
            (210.0, 1860.0),
        ],
    )
    .unwrap();
    let mut photo = image::RgbImage::new(1800, 2200);
    imageproc::geometric_transformations::warp_into(
        &sheet,
        p,
        imageproc::geometric_transformations::Interpolation::Bilinear,
        imageproc::geometric_transformations::Border::Constant(image::Rgb([70, 52, 40])),
        &mut photo,
    );
    let mut b = vec![];
    photo
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut b, 92,
        ))
        .unwrap();
    b
}

#[test]
fn everything_against_a_real_server() {
    let Ok(url) = std::env::var("WHITEPAPER_E2E_URL") else {
        eprintln!("skipped: WHITEPAPER_E2E_URL is not set");
        return;
    };
    let password = std::env::var("WHITEPAPER_E2E_PASSWORD").unwrap();
    let queue = init();
    let base = std::env::temp_dir().join(format!("wp-e2e-app-{}", util::unique()));
    let dir = base.join("data");
    std::fs::create_dir_all(&dir).unwrap();
    let s = Screen::with_key(&queue, &dir, Some(key::Key::new()));
    let ui = || s.ctl.app.global::<Ui>();
    let panel = || s.ctl.app.global::<Panel>();
    let get = |path: &str| -> Value { s.engine.ask_home(|c| c.get(path, &[])).unwrap() };
    let quiet = || s.until("answered", |_| !panel().get_loading());
    let toast = |t: &str| s.until(t, |_| ui().get_toast().contains(t));
    // to the top of a page, for what stands there
    let top = || {
        for _ in 0..6 {
            s.drag((206.0, 250.0), (206.0, 700.0));
        }
        s.pump(700);
    };
    let write = |field: &str, t: &str| {
        s.settle();
        for _ in 0..14 {
            if s.find(field)
                .is_some_and(|e| e.absolute_position().y < 760.0)
            {
                break;
            }
            s.drag((206.0, 640.0), (206.0, 400.0));
            s.pump(700);
        }
        s.write(field, t);
    };
    s.write("Server address", &url);
    s.write("User name", "admin");
    s.write("Password", &password);
    s.tap("Sign in");
    s.wait("Is this your server?");
    s.tap("It is the same");
    s.until("home", |_| ui().get_page() == Page::Home);
    s.until("sync done", |s| !s.engine.progress().running);

    // ---- something to work with: a memo of several pages, a second one, and a photo ----
    let mark = util::unique();
    {
        let mut st = s.engine.store().unwrap();
        for (title, lines) in [("Contract", 130), ("Annex", 60)] {
            let m = Memo {
                title: format!("{title} {mark}"),
                line: String::new(),
                text: (0..lines)
                    .map(|i| format!("Line {i} about {title} and rent {mark}\n\n"))
                    .collect(),
                look: Look::default(),
            };
            st.file_memo(&m, &Default::default()).unwrap();
        }
        let name = format!("photo-{mark}.jpg");
        st.enqueue(
            &mut &photo()[..],
            &name,
            "image/jpeg",
            Some(&format!("Photo {mark}")),
            &[],
        )
        .unwrap();
    }
    s.ctl.sync(true);
    let id_of = |title: &str| -> Option<i64> {
        let f = Filter::default();
        let l = s.engine.store().unwrap().list(&f, 1000, 0).unwrap();
        l.iter()
            .find(|d| d.title == format!("{title} {mark}"))
            .map(|d| d.id)
    };
    s.until("read by the server", |s| {
        if !s.engine.progress().running {
            s.ctl.sync(false);
        }
        s.pump(500);
        ["Contract", "Annex", "Photo"]
            .iter()
            .all(|t| id_of(t).is_some())
    });
    let (contract, annex, picture) = (
        id_of("Contract").unwrap(),
        id_of("Annex").unwrap(),
        id_of("Photo").unwrap(),
    );
    let doc = |id: i64| get(&format!("/api/documents/{id}/"));
    let pages = doc(contract)["page_count"].as_i64().unwrap();
    assert!(pages >= 3, "{pages}");

    // ---- labels and fields ----
    s.tap("Settings");
    s.scroll_tap("Manage");
    for (list, new, name, more) in [
        ("Tags", "New tag", format!("Rent {mark}"), None),
        (
            "Correspondents",
            "New correspondent",
            format!("Landlord {mark}"),
            None,
        ),
        (
            "Storage paths",
            "New storage path",
            format!("House {mark}"),
            Some(("Path template", "house/{{ title }}")),
        ),
    ] {
        s.scroll_tap(list);
        s.tap(new);
        s.write("Name", &name);
        if let Some((f, v)) = more {
            s.write(f, v);
        }
        write("Text to look for in new documents", &mark);
        s.tap("Save");
        s.wait(&name);
        s.ctl.back();
        s.pump(100);
    }
    s.scroll_tap("Custom fields");
    for (name, kind) in [("Amount", "Amount of money"), ("State", "Selection")] {
        s.tap("New custom field");
        s.write("Name", &format!("{name} {mark}"));
        s.tap("Type");
        s.tap(kind);
        if kind == "Selection" {
            s.write("Option 1", "Open");
            s.tap("Add option");
            s.write("Option 2", "Paid");
        }
        s.tap("Save");
        s.wait(&format!("{name} {mark}"));
    }
    while ui().get_page() != Page::Home {
        s.ctl.back();
        s.pump(100);
    }
    let open = |id: i64| {
        s.ctl
            .event(whitepaper_app::phone::Event::Shortcut(format!("doc-{id}")));
        s.until("open", |_| ui().get_page() == Page::Document);
        s.tap("Details");
        s.until("shown", |s| {
            s.has(&format!("Title: {}", ui().get_doc_title()))
        });
    };

    // ---- one document: suggestions, all fields ----
    open(contract);
    s.scroll_tap(&format!("Take over Tag: Rent {mark}"));
    s.until("tagged", |_| {
        !doc(contract)["tags"].as_array().unwrap().is_empty()
    });
    s.tap("Edit");
    s.scroll_tap("Next free serial number");
    s.until("a number", |s| {
        s.find("Archive serial number")
            .and_then(|e| e.accessible_value())
            .is_some_and(|v| !v.is_empty())
    });
    s.scroll_tap("Storage path");
    s.tap(&format!("House {mark}"));
    s.scroll_tap("Add a custom field");
    s.tap(&format!("Amount {mark}"));
    write(&format!("Amount {mark}"), "EUR12.50");
    s.scroll_tap("Add a custom field");
    s.tap(&format!("State {mark}"));
    s.scroll_tap(&format!("State {mark}"));
    s.tap("Paid");
    s.tap("Save");
    s.until("kept by the server", |_| {
        doc(contract)["custom_fields"].as_array().unwrap().len() == 2
    });
    let d = doc(contract);
    assert!(
        d["archive_serial_number"].is_i64() && d["storage_path"].is_i64(),
        "{d}"
    );
    assert!(d["custom_fields"].to_string().contains("EUR12.50"), "{d}");
    top();
    s.scroll_tap("More");
    s.scroll_tap("Similar documents");
    s.wait(&format!("Annex {mark}"));
    s.ctl.back();

    // ---- its file: turned, a page less, split ----
    let start = || {
        s.engine
            .store()
            .unwrap()
            .detail(contract)
            .unwrap()
            .unwrap()
            .raw["modified"]
            .to_string()
    };
    let was = start();
    s.scroll_tap("Turn right");
    s.tap("Turn");
    s.until("turned and taken over", |_| {
        start() != was && !ui().get_doc_processing()
    });
    s.tap("More");
    write("Pages to delete", &pages.to_string());
    s.scroll_tap("Delete pages");
    s.wait("Delete 1 page for good?");
    s.tap("Delete");
    s.until("one page less", |s| {
        let d = s.engine.store().unwrap().detail(contract).unwrap().unwrap();
        d.pages == Some(pages - 1) && !ui().get_doc_processing()
    });
    s.tap("More");
    write("Split into documents", "1, 2");
    s.scroll_tap("Split");
    s.wait("Make 2 new documents of this one?");
    s.tap("Split");
    let titled = |t: &str| {
        let l = get("/api/documents/?page_size=1000&fields=id,title");
        l["results"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|d| d["title"].as_str().unwrap().contains(t))
            .count()
    };
    s.until("two more", |s| {
        s.pump(500);
        titled(&format!("Contract {mark}")) >= 3
    });

    // ---- sharing: a link anybody can open, and who may see it ----
    s.until("back", |_| ui().get_page() == Page::Document);
    s.tap("More");
    s.tap("Share link");
    s.scroll_tap("Create link");
    s.until("handed over", |s| !s.phone.sent.lock().unwrap().is_empty());
    let link = s.phone.sent.lock().unwrap()[0].clone();
    let path = format!("/share/{}", link.rsplit('/').next().unwrap());
    let f = s.engine.ask_home(|c| c.bytes(&path)).unwrap();
    assert!(f.starts_with(b"%PDF"));
    quiet();
    s.scroll_tap("Revoke");
    s.wait("Revoke this link?");
    s.tap("Revoke");
    s.until("no longer", |s| {
        s.engine.ask_home(|c| c.bytes(&path)).is_err()
    });
    s.ctl.back();
    // saving a file from the server
    s.tap("Save the original");
    toast("Saved, ");
    assert!(
        std::fs::read_dir(&base)
            .unwrap()
            .flatten()
            .any(|f| std::fs::read(f.path()).is_ok_and(|b| b.starts_with(b"%PDF")))
    );
    while ui().get_page() != Page::Home {
        s.ctl.back();
        s.pump(100);
    }

    // ---- a photo: cut as proposed, then cleaned up ----
    open(picture);
    s.until("a proposal", |_| {
        ui().get_doc_proposal().contains("does not seem to fit")
    });
    s.tap("Look at it");
    s.until("pictures", |s| {
        s.has("Page after cutting") && !s.has("Page after cutting, loading")
    });
    s.pump(200);
    s.shot("r01-proposal");
    s.scroll_tap("Cut to fit");
    s.until("cut", |_| {
        get(&format!("/api/documents/{picture}/crops/"))["pages"][0]["state"] == "applied"
    });
    s.until("taken over", |_| !ui().get_doc_processing());
    s.tap("More");
    s.scroll_tap("Clean up scan");
    s.wait("Black and white");
    s.until("preview", |s| {
        s.has("The page") && !s.has("The page, loading")
    });
    s.shot("r02-clean");
    s.scroll_tap("Apply");
    s.until("cleaned", |_| {
        get(&format!("/api/documents/{picture}/looks/"))["pages"][0]["look"] == "bw"
    });
    s.until("taken over", |_| !ui().get_doc_processing());
    while ui().get_page() != Page::Home {
        s.ctl.back();
        s.pump(100);
    }

    // ---- searching and filtering as the server does, and a view of it ----
    s.tap("Documents");
    let count = |n: &str| s.until(n, |s| s.labels().iter().any(|l| l == n));
    let search = |q: &str| {
        ui().set_query(q.into());
        ui().invoke_query_changed(q.into());
    };
    search(&format!("title:annex AND {mark}"));
    count("1 document");
    search("");
    s.tap("Filter");
    s.pump(400);
    s.scroll_tap("Custom field");
    s.wait("Condition");
    s.tap("Field");
    s.tap(&format!("State {mark}"));
    s.tap("Value");
    s.tap("Paid");
    s.tap("Apply");
    s.pump(400);
    s.scroll_tap("Save as a view…");
    s.write("Name", &format!("Paid {mark}"));
    s.tap("Save");
    toast("The view was saved.");
    let views = get("/api/saved_views/");
    let v = views["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|v| v["name"] == format!("Paid {mark}"))
        .unwrap()
        .clone();
    let q = whitepaper_mobile_core::views::query(&v);
    // the phone and the server find the same in it
    let theirs = s.engine.find(&q).unwrap();
    let f = Filter {
        view: v["id"].as_i64(),
        ..Default::default()
    };
    let mut mine: Vec<i64> = s
        .engine
        .store()
        .unwrap()
        .list(&f, 100, 0)
        .unwrap()
        .iter()
        .map(|d| d.id)
        .collect();
    mine.sort_unstable();
    let mut sorted = theirs.clone();
    sorted.sort_unstable();
    assert!(
        mine == sorted && mine.contains(&contract),
        "{mine:?} {theirs:?}"
    );
    s.tap("Filter");
    s.tap("Clear all filters");
    s.tap("Done");

    // ---- several at once ----
    search(&format!("title:annex OR title:photo {mark}"));
    search(&mark);
    s.until("listed", |_| {
        ui().get_docs().iter().any(|d| d.id as i64 == annex)
    });
    ui().invoke_tick_start();
    ui().invoke_open_doc(annex as i32);
    ui().invoke_open_doc(picture as i32);
    s.wait("2 selected");
    s.tap("Actions");
    s.tap("Set correspondent");
    s.tap(&format!("Landlord {mark}"));
    s.until("both", |_| {
        [annex, picture]
            .iter()
            .all(|d| doc(*d)["correspondent"].is_i64())
    });
    ui().invoke_tick_start();
    ui().invoke_open_doc(annex as i32);
    ui().invoke_open_doc(contract as i32);
    s.tap("Actions");
    s.scroll_tap("Merge");
    s.wait("2. ");
    s.tap("Merge");
    s.until("merged", |s| {
        s.pump(500);
        titled(&format!("Annex {mark}")) >= 2
    });
    ui().invoke_tick_start();
    ui().invoke_open_doc(annex as i32);
    ui().invoke_open_doc(contract as i32);
    s.tap("Actions");
    s.scroll_tap("Save as ZIP");
    toast("Saved, ");
    assert!(
        std::fs::read(base.join("documents.zip"))
            .unwrap()
            .starts_with(b"PK")
    );
    s.ctl.back();
    s.ctl.back();
    s.ctl.back();
    s.ctl.back();

    // ---- administration ----
    while ui().get_page() != Page::Home {
        s.ctl.back();
        s.pump(100);
    }
    s.tap("Settings");
    s.tap("Tasks");
    s.wait("Dismiss finished");
    s.tap("Dismiss finished");
    s.wait("The server has nothing to report.");
    s.ctl.back();
    s.tap("Administration");
    s.tap("Users and groups");
    s.tap("New group");
    s.write("Name", &format!("Family {mark}"));
    s.tap("Choose permissions");
    s.tap("View documents");
    s.ctl.back();
    s.tap("Save");
    s.wait(&format!("Family {mark}"));
    s.scroll_tap("New user");
    s.write("Username", &format!("u{mark}"));
    s.write("Password", "short");
    s.tap("Save");
    s.until("refused, with the reason", |_| {
        panel().get_problem().contains("too short")
    });
    s.write("Password", "long enough 1");
    s.scroll_tap(&format!("Family {mark}"));
    s.tap("Save");
    s.wait(&format!("u{mark}"));
    let users = get("/api/users/?page_size=1000");
    let u = users["results"]
        .as_array()
        .unwrap()
        .iter()
        .find(|u| u["username"] == format!("u{mark}"))
        .unwrap()
        .clone();
    assert!(
        u["groups"].as_array().unwrap().len() == 1 && u["is_superuser"] == false,
        "{u}"
    );
    // its name stands among the members of the group, too
    quiet();
    panel().invoke_act("user".into(), u["id"].to_string().into());
    s.scroll_tap("Delete user");
    s.wait("Their documents stay.");
    s.tap("Delete");
    s.until("gone", |_| {
        !get("/api/users/?page_size=1000")
            .to_string()
            .contains(&format!("u{mark}"))
    });
    quiet();
    s.ctl.back();

    s.tap("Server settings");
    s.wait("Reading text (OCR)");
    s.write("Name of this archive", "Papers");
    s.tap("Save name");
    s.until("named", |_| get("/api/config/1/")["app_title"] == "Papers");
    quiet();
    s.scroll_tap("Look into folders inside it as well");
    s.until("switched", |_| {
        get("/api/config/1/")["consumer_recursive"] == true
    });
    quiet();
    write("Template", "{{ created_year }}/{{ title }}");
    s.scroll_tap("What would the newest document be called?");
    s.wait("The newest document would be");
    s.tap("OK");
    write("Delete for good after", "45");
    s.scroll_tap("Save days");
    s.until("days", |_| get("/api/config/1/")["empty_trash_delay"] == 45);
    quiet();
    s.scroll_tap("Back to the server's own");
    s.until("taken back", |_| {
        get("/api/config/1/")["empty_trash_delay"].is_null()
    });
    quiet();
    s.shot("r03-config");
    while panel().get_title() != "Administration" {
        s.ctl.back();
        s.pump(100);
        if ui().get_dialog_open() {
            s.tap("Discard");
        }
    }

    s.tap("State and numbers");
    s.wait("In the archive");
    s.shot("r04-state");
    s.ctl.back();
    s.tap("Server backup");
    s.wait("Back up now");
    s.tap("Settings");
    s.wait("Run automatically");
    if get("/api/backup/")["settings"]["local"]["enabled"] == false {
        s.scroll_tap("Write archives to a directory");
    }
    write("Keep the newest", "2");
    s.tap("Save");
    s.until("kept", |_| {
        get("/api/backup/")["settings"]["local"]["keep_last"] == 2
    });
    s.until("back", |_| panel().get_title() == "Server backup");
    quiet();
    if get("/api/backup/")["settings"]["local"]["enabled"] == false {
        panic!(
            "local archives are off: {}",
            get("/api/backup/")["settings"]
        );
    }
    s.tap("Back up now");
    s.until("backed up", |s| {
        s.pump(500);
        let r = get("/api/backup/runs/");
        r[0]["status"] == "success"
    });
    quiet();
    s.shot("r05-backup");
    s.scroll_tap("Verify");
    toast("Verified: ");
    s.scroll_tap("Save on this phone");
    toast("Saved, ");
    s.ctl.back();

    // an archive that is none: sent in parts, looked at and refused with a reason
    std::fs::write(base.join("export.zip"), vec![7u8; 17 << 20]).unwrap();
    s.tap("Import from paperless-ngx");
    s.scroll_tap("Choose ZIP file");
    s.wait("export.zip cannot be imported");
    s.ctl.back();
    s.ctl.back();

    // ---- the account ----
    s.tap("Account");
    s.write("First name", "Ada");
    s.tap("Save profile");
    s.until("kept", |_| get("/api/profile/")["first_name"] == "Ada");
    quiet();
    s.tap("Password");
    s.write("Current password", "not this one");
    s.write("New password", "something else 1");
    s.write("Repeat new password", "something else 1");
    s.tap("Change password");
    s.until("refused", |_| panel().get_problem().contains("incorrect"));
    s.write("Current password", &password);
    s.tap("Change password");
    toast("The password was changed.");
    s.tap("Password");
    s.write("Current password", "something else 1");
    s.write("New password", &password);
    s.write("Repeat new password", &password);
    s.tap("Change password");
    s.until("as before", |_| panel().get_title() == "Account");
    quiet();
    s.tap("Two-factor authentication");
    s.wait("6-digit code");
    s.write("6-digit code", "000000");
    s.tap("Turn on");
    s.wait("That code is not valid.");
    s.ctl.back();
    s.tap("Phones");
    s.wait("This server's key");
    s.shot("r06-phones");
    s.ctl.back();
    s.tap("API token");
    s.tap("Generate new token");
    s.tap("Generate");
    s.until("a new one", |s| s.has("Send or copy"));
    // this phone is still signed in
    assert!(get("/api/profile/")["first_name"] == "Ada");
    while ui().get_page() != Page::Home {
        s.ctl.back();
        s.pump(100);
    }
    s.ctl.sync(true);
    s.until("still in sync", |s| {
        !s.engine.progress().running && s.engine.store().unwrap().get("sync_error").is_none()
    });
    assert_eq!(
        json!(s.engine.store().unwrap().notices().unwrap().len()),
        json!(0)
    );
    let _ = std::fs::remove_dir_all(&base);
}
