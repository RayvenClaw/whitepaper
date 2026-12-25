//! Writing, the pages about the server, the lock and the settings, as a user meets them.
#[allow(dead_code)]
mod screen;
#[allow(dead_code)]
#[path = "../../core/tests/server/mod.rs"]
mod server;

use screen::{Screen, init};
use server::Server;
use slint::{ComponentHandle, Model};
use whitepaper_app::{Desk, Page, Ui, phone::Event};
use whitepaper_mobile_core::{places, sync::Connection, util};

const WIFI: Option<Connection> = Some(Connection { free: true });

fn page(s: &Screen, name: &str) {
    s.pump(250);
    s.shot(name);
    s.narrow(name);
    s.stretched(name);
}

/// Whether to ask before uploading.
fn details(s: &Screen, ask: bool) {
    let v = if ask { "1" } else { "0" };
    let desk = s.ctl.app.global::<Desk>();
    desk.invoke_set("upload_details".into(), v.into());
}

/// A photo of an Austrian receipt's QR code.
fn receipt() -> Vec<u8> {
    const CODE: &str = include_str!("receipt.txt");
    let rows: Vec<&str> = CODE.lines().collect();
    let img = image::GrayImage::from_fn(900, 900, |x, y| {
        let at = |v: u32| (v as usize).checked_sub(100).map(|v| v / 12);
        let ink = at(y)
            .zip(at(x))
            .and_then(|(r, c)| rows.get(r)?.as_bytes().get(c))
            .is_some_and(|b| *b == b'#');
        image::Luma([if ink { 30 } else { 230 }])
    });
    let mut b = vec![];
    image::DynamicImage::ImageLuma8(img)
        .into_rgb8()
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut b, 90,
        ))
        .unwrap();
    b
}

#[test]
fn everything_beside_the_library() {
    let queue = init();
    let base = std::env::temp_dir().join(format!("wp-desk-{}", util::unique()));
    let dir = base.join("data");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(base.join("auto")).unwrap();
    let srv = Server::start();
    let soon = util::add_days(&util::today(), 2);
    for (id, t) in [
        (1, "Electricity bill"),
        (2, "Passport"),
        (3, "Rental agreement"),
    ] {
        srv.add(id, t);
        let mut st = srv.state();
        let d = st.docs.get_mut(&id).unwrap();
        d["tags"] = serde_json::json!([2]);
        if id == 1 {
            d["custom_fields"] = serde_json::json!([{"field": 7, "value": soon}]);
        }
    }
    srv.state().fields =
        vec![serde_json::json!({"id": 7, "name": "Due", "data_type": "date", "extra_data": {}})];
    srv.state().trash = vec![
        serde_json::json!({"id": 90, "title": "Old flyer", "created": "2026-01-02", "deleted_at": util::now()}),
        serde_json::json!({"id": 91, "title": "Thrown away by mistake", "created": "2026-01-02", "deleted_at": util::now()}),
    ];

    let s = Screen::start(&queue, &dir);
    let ui = || s.ctl.app.global::<Ui>();
    let desk = || s.ctl.app.global::<Desk>();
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
    s.wait("Electricity bill");

    // ---- a memo from a template, without a connection ----
    *s.phone.net.lock().unwrap() = None;
    s.tap("Add");
    s.pump(300);
    s.shot("d01-add");
    s.tap("Write a memo");
    s.tap("Save as PDF");
    s.wait("nothing written yet");
    s.tap("Templates");
    s.pump(300);
    s.shot("d02-templates");
    s.tap("Use Checklist");
    s.until("the template", |_| desk().get_text().starts_with("- [ ]"));
    s.write("Title", "Holiday");
    s.write(
        "Text",
        "## Pack\n- [ ] passport\n- [x] tickets 😀\n\n**Do not forget** the keys.",
    );
    s.wait("cannot be printed");
    page(&s, "d03-memo");
    s.tap("Preview");
    s.until("memo drawn", |s| {
        s.has("Page 1") && !s.has("Page 1, loading")
    });
    s.shot("d04-memo-preview");
    s.ctl.back();
    assert_eq!(ui().get_page(), Page::Memo);
    // what was written is still there after a look elsewhere
    s.ctl.back();
    s.tap("Add");
    s.tap("Write a memo");
    s.until("the draft", |_| desk().get_title() == "Holiday");
    s.tap("Save as PDF");
    s.wait("Holiday: Waiting");
    s.until("no draft any more", |s| {
        s.engine.store().unwrap().get("memo_draft").is_none()
    });
    s.ctl.back();

    // ---- a letter; asked for details first ----
    s.tap("Settings");
    s.scroll_tap("Scanning and uploads");
    page(&s, "d05-filing");
    // a label for new documents that does not exist yet
    *s.phone.net.lock().unwrap() = WIFI;
    s.tap("Tags");
    s.until("open", |_| ui().get_pick_open());
    ui().set_pick_query("Household".into());
    ui().invoke_pick_query_changed("Household".into());
    s.tap("Create Household");
    s.until("made", |_| {
        srv.state().tags.iter().any(|t| t["name"] == "Household")
    });
    s.until("chosen", |_| {
        ui().get_pick_items().iter().any(|i| i.selected)
    });
    s.tap("Apply");
    s.until("kept", |_| desk().get_up_tags() == "Household");
    desk().invoke_act("clear-default".into(), "tags".into());
    *s.phone.net.lock().unwrap() = None;
    s.scroll_tap("Ask before uploading");
    s.scroll_tap("Fine");
    assert!(desk().get_details() && desk().get_scan_quality() == 2);
    s.ctl.back();
    s.ctl.back();
    s.tap("Add");
    s.tap("Write a letter");
    s.write(
        "To",
        "Energy Company\nCustomer service\nSide street 5\n1020 Vienna",
    );
    s.write("From", "Eva Example\nMain street 1\n1010 Vienna");
    s.write("Place and date", "Vienna, 23 December 2026");
    s.tap("Remember");
    s.until("kept", |s| s.engine.store().unwrap().contacts().len() == 1);
    page(&s, "d06-letter");
    s.write("Subject", "Cancellation of contract no. 4711");
    s.write("Text", "Dear Sir or Madam,\n\nI hereby cancel the contract named above.\n\nYours faithfully,\nEva Example");
    s.tap("Preview");
    s.until("letter drawn", |s| {
        s.has("Page 1") && !s.has("Page 1, loading")
    });
    s.shot("d07-letter-preview");
    s.ctl.back();
    s.tap("Save as PDF");
    s.wait("Before it is filed");
    page(&s, "d08-details");
    s.tap("Tags");
    s.wait("Inbox");
    s.tap("Inbox");
    s.tap("Apply");
    s.tap("File it");
    s.wait("Cancellation of contract no. 4711: Waiting");
    assert_eq!(
        s.engine.store().unwrap().uploads().unwrap()[1].about.tags,
        [1]
    );
    s.ctl.back();
    // the next letter knows the sender and the address book
    s.tap("Add");
    s.tap("Write a letter");
    s.until("the sender", |_| {
        desk().get_sender().starts_with("Eva Example")
            && desk().get_place_date().starts_with("Vienna, ")
    });
    s.tap("Address book");
    s.tap("Use Energy Company");
    s.until("the address", |_| {
        desk().get_recipient().contains("1020 Vienna")
    });
    s.ctl.back();
    details(&s, false);

    // ---- files that wait for an answer are not lost ----
    details(&s, true);
    *s.phone.files.lock().unwrap() = vec![("shared.pdf".into(), b"%PDF-1.4 hello".to_vec())];
    s.tap("Add");
    s.pump(300);
    s.tap("Add files");
    s.wait("Before it is filed");
    let kept = |s: &Screen| s.engine.store().unwrap().get("pending_files").is_some();
    s.until("kept", kept);
    drop(s);
    let s = Screen::start(&queue, &dir);
    let ui = || s.ctl.app.global::<Ui>();
    s.wait("Before it is filed");
    *s.phone.net.lock().unwrap() = None;
    s.ctl.event(Event::Shortcut("memo".into()));
    s.until("filed as it is", |s| {
        let s = s.engine.store().unwrap();
        s.uploads().unwrap().iter().any(|u| u.name == "shared.pdf")
            && s.get("pending_files").is_none()
    });
    s.pump(200);
    while ui().get_page() != Page::Home {
        s.ctl.back();
        s.pump(50);
    }
    details(&s, false);

    // ---- a receipt: its code says it all; also when the app is ended while it asks ----
    details(&s, true);
    *s.phone.photo.lock().unwrap() = Some(receipt());
    s.tap("Add");
    s.pump(300);
    s.tap("Scan receipt");
    s.wait("Before it is filed");
    s.until("kept", kept);
    drop(s);
    let s = Screen::start(&queue, &dir);
    let ui = || s.ctl.app.global::<Ui>();
    let desk = || s.ctl.app.global::<Desk>();
    s.wait("Before it is filed");
    assert_eq!(desk().get_file_title(), "Receipt 22 Dec 2026, 27,10 €");
    assert_eq!(desk().get_file_date(), "2026-12-22");
    s.tap("File it");
    s.wait("Receipt 22 Dec 2026, 27,10 €: ");
    s.ctl.back();
    details(&s, false);
    *s.phone.net.lock().unwrap() = None;

    // ---- notes from elsewhere ----
    s.tap("Settings");
    s.scroll_tap("Memos and letters");
    page(&s, "d09-writing");
    s.tap("Import notes");
    s.wait("Garden plan: Waiting");
    *s.phone.net.lock().unwrap() = WIFI;
    s.ctl.event(Event::Network);
    s.wait("Garden plan: In the library");
    s.wait("Holiday: In the library");
    s.ctl.back();

    // ---- deadlines and news ----
    s.tap("Settings");
    page(&s, "d10-settings");
    s.scroll_tap("Notifications");
    s.tap("Due");
    s.pump(100);
    s.tap("Notifications");
    page(&s, "d11-notify");
    s.until("kept", |s| {
        let s = s.engine.store().unwrap();
        s.flag("notify", false) && s.get("deadline_field").is_some_and(|f| !f.is_empty())
    });
    // the app is not in front: what comes in now is told
    whitepaper_app::ctl::event(Event::Paused);
    s.pump(50);
    srv.add(60, "Brand new");
    whitepaper_app::ctl::background(&s.engine, &*s.phone);
    {
        let told = s.phone.told.lock().unwrap();
        assert!(
            told.iter().any(|t| t == "New document: Brand new"),
            "{told:?}"
        );
        assert!(
            told.iter()
                .any(|t| t.starts_with("Due ") && t.ends_with("Electricity bill")),
            "{told:?}"
        );
    }
    let n = s.phone.told.lock().unwrap().len();
    whitepaper_app::ctl::background(&s.engine, &*s.phone);
    assert_eq!(s.phone.told.lock().unwrap().len(), n, "told once");
    whitepaper_app::ctl::event(Event::Resumed);
    s.ctl.back();
    s.ctl.back();
    s.wait("Deadlines");
    page(&s, "d12-home");

    // ---- what the server does, and its trash ----
    s.tap("Settings");
    s.tap("Tasks");
    s.wait("Done");
    page(&s, "d13-tasks");
    s.ctl.back();
    s.scroll_tap("Trash");
    s.wait("Thrown away by mistake");
    page(&s, "d14-trash");
    desk().invoke_act("restore".into(), "91".into());
    s.until("brought back", |_| srv.state().trash.len() == 1);
    s.until("shown", |s| !s.has("Thrown away by mistake"));
    s.tap("Delete for good");
    s.wait("Delete for good?");
    s.tap("Delete");
    s.wait("The trash is empty.");
    s.ctl.back();

    // ---- the emergency folder ----
    s.scroll_tap("Emergency folder");
    s.pump(100);
    desk().invoke_act("pick".into(), "emergency".into());
    s.until("open", |s| s.ctl.app.global::<Ui>().get_pick_open());
    s.pump(50);
    let tag = s
        .labels()
        .into_iter()
        .find(|l| l == "Bill" || l == "Bills" || l == "Invoices");
    let tag = tag.unwrap_or_else(|| {
        ui().get_pick_items()
            .iter()
            .find(|i| i.id == 2)
            .unwrap()
            .name
            .to_string()
    });
    s.tap(&tag);
    s.wait("Passport");
    s.write(
        "For your relatives",
        "Call Ann first. The keys are with the neighbours.",
    );
    page(&s, "d15-emergency");
    s.tap("Save ZIP");
    s.until("saved", |s| {
        let t = s.ctl.app.global::<Ui>().get_toast();
        t.starts_with("Saved, with") && !s.ctl.app.global::<Desk>().get_exporting()
    });
    let zip = std::fs::read(base.join("Emergency folder.zip")).unwrap();
    assert!(zip.starts_with(b"PK\x03\x04") && zip.windows(18).any(|w| w == b"00 Read this first"));
    s.tap("Print list");
    s.until("handed over", |s| {
        s.phone.handed_over.lock().unwrap().is_some()
    });
    s.ctl.back();

    // ---- lists the way one likes them ----
    s.scroll_tap("Lists and start page");
    page(&s, "d16-look");
    s.scroll_tap("Compact");
    s.scroll_tap("Most used");
    s.ctl.back();
    s.ctl.back();
    s.tap("Documents");
    s.pump(300);
    s.shot("d17-compact");
    s.tap("Sort");
    s.tap("The other way round");
    s.pump(200);
    assert!(ui().get_filter_reverse());
    s.ctl.back();

    // ---- headers of one's own ----
    s.tap("Settings");
    s.scroll_tap("Own HTTP headers");
    s.write("Name", "Authorization");
    s.write("Value", "x");
    s.tap("Add header");
    s.wait("sets “authorization” itself");
    s.write("Name", "X-Gate");
    s.write("Value", "secret-key");
    s.tap("Add header");
    s.wait("X-Gate");
    page(&s, "d18-headers");
    assert!(!s.labels().iter().any(|l| l.contains("secret-key")));
    s.ctl.back();

    // ---- space ----
    s.scroll_tap("Sync and storage");
    page(&s, "d19-storage");
    s.scroll_tap("Sync log");
    s.wait("In sync");
    page(&s, "d20-log");
    s.ctl.back();
    assert_eq!(ui().get_page(), Page::Storage);
    s.ctl.back();
    s.scroll_tap("What's new");
    page(&s, "d21-news");
    s.ctl.back();

    // ---- the lock ----
    s.scroll_tap("Security");
    *s.phone.finger.lock().unwrap() = false;
    s.tap("Lock the app");
    s.until("answered", |s| s.quiet());
    assert!(
        !desk().get_lock(),
        "only somebody who can open it switches it on"
    );
    *s.phone.finger.lock().unwrap() = true;
    s.tap("Lock the app");
    s.until("on", |s| s.ctl.app.global::<Desk>().get_lock());
    s.tap("At once");
    page(&s, "d22-security");
    *s.phone.finger.lock().unwrap() = false;
    whitepaper_app::ctl::event(Event::Paused);
    whitepaper_app::ctl::event(Event::Resumed);
    s.wait("Unlock");
    s.pump(100);
    s.shot("d23-locked");
    // what was asked for from outside waits until it is open
    s.ctl.event(Event::Shortcut("memo".into()));
    s.pump(100);
    assert!(desk().get_locked() && ui().get_page() == Page::Security);
    *s.phone.finger.lock().unwrap() = true;
    s.tap("Unlock");
    s.until("open", |s| {
        !s.ctl.app.global::<Desk>().get_locked()
            && s.ctl.app.global::<Ui>().get_page() == Page::Memo
    });

    // ---- another server ----
    s.ctl.back();
    s.tap("Settings");
    s.tap("Servers");
    s.wait("Add a server");
    page(&s, "d24-servers");
    s.tap("Add a server");
    s.until("the other one", |_| {
        places::active(&dir).ends_with("instances/1")
    });
    let other = places::active(&dir);
    assert!(
        whitepaper_mobile_core::Store::open(&other)
            .unwrap()
            .flag("lock", false)
    );
    // the app starts anew there: nothing yet, but the way back is open
    drop(s);
    whitepaper_mobile_core::Store::open(&other)
        .unwrap()
        .set("lock", "0")
        .unwrap();
    let s = Screen::start(&queue, &dir);
    s.wait("Server address");
    page(&s, "d25-second-server");
    s.scroll_tap("Own HTTP headers");
    s.wait("Add header");
    s.ctl.back();
    s.wait("Server address");
    s.scroll_tap("Open another server");
    s.wait("Open now: Not signed in");
    let first = format!("Open {}", srv.url.split("://").nth(1).unwrap());
    s.tap(&first);
    s.until("the first one", |_| places::active(&dir) == dir);

    // ---- scheduled backups cover the servers that are not open, too ----
    for d in [&dir, &other] {
        let s = whitepaper_mobile_core::Store::open(d).unwrap();
        s.set("backup_every", "daily").unwrap();
    }
    whitepaper_app::ctl::background(&s.engine, &*s.phone);
    assert_eq!(std::fs::read_dir(base.join("auto")).unwrap().count(), 2);
    let _ = std::fs::remove_dir_all(&base);
}
