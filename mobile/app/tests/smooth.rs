//! How long the screen stands still: a large library, on a phone that is busy.
#[allow(dead_code)]
mod screen;

use screen::{Screen, init};
use serde_json::json;
use slint::ComponentHandle;
use std::{
    path::Path,
    sync::mpsc::channel,
    time::{Duration, Instant},
};
use whitepaper_app::{Page, Ui};
use whitepaper_mobile_core::{
    Store,
    store::{self, Filter},
    util,
};

fn library(dir: &Path, n: i64) {
    let words = [
        "Rechnung",
        "Vertrag",
        "Strom",
        "Wasser",
        "Versicherung",
        "Steuer",
        "Miete",
        "Auto",
        "Schule",
        "Arzt",
    ];
    let mut s = Store::open(dir).unwrap();
    for (k, v) in [
        ("server", "http://127.0.0.1:1"),
        ("user", "eva"),
        ("token", "t"),
        ("synced", "2026-12-24T10:00:00Z"),
    ] {
        s.set(k, v).unwrap();
    }
    let thumb = {
        let i = image::RgbImage::from_fn(500, 707, |x, y| {
            image::Rgb(if y % 28 < 9 && (60..420).contains(&x) && y > 60 {
                [90; 3]
            } else {
                [255; 3]
            })
        });
        let mut b = std::io::Cursor::new(vec![]);
        i.write_to(&mut b, image::ImageFormat::Png).unwrap();
        b.into_inner()
    };
    std::fs::create_dir_all(s.root()).unwrap();
    let tx = s.tx().unwrap();
    let list = |what: &str, n: i64| -> Vec<serde_json::Value> {
        (1..=n)
            .map(|i| json!({"id": i, "name": format!("{what} {i}"), "color": "#a6cee3", "is_inbox_tag": what == "Tag" && i == 1}))
            .collect()
    };
    store::put_entities(&tx, "tags", &list("Tag", 60)).unwrap();
    store::put_entities(&tx, "correspondents", &list("Company", 200)).unwrap();
    store::put_entities(&tx, "document_types", &list("Type", 12)).unwrap();
    for id in 1..=n {
        let w = |k: i64| words[((id * k) % 10) as usize];
        let text: String = (0..300)
            .map(|i| format!("{} {} ", w(i + 1), (id * i) % 5000))
            .collect();
        store::put_doc(&tx, &json!({"id": id, "title": format!("{} {} {id}", w(1), w(3)), "content": text,
            "created": format!("20{:02}-{:02}-{:02}", 26 - id * 20 / (n + 1), id % 12 + 1, id % 28 + 1),
            "added": format!("2024-01-01T00:{:02}:{:02}Z", id / 60 % 60, id % 60), "modified": "m", "correspondent": id % 200 + 1, "document_type": id % 12 + 1,
            "tags": if id % 40 == 0 { vec![1, id % 59 + 2] } else { vec![id % 59 + 2, id % 7 + 2] }, "notes": [], "custom_fields": [],
            "original_file_name": "a.pdf", "mime_type": "application/pdf", "page_count": 1, "user_can_change": true, "versions": [{"checksum": id.to_string()}]})).unwrap();
        tx.execute(
            "INSERT INTO files (doc, kind, etag, size, rev) VALUES (?1, 'thumb', 'e', 1, 'm'), (?1, 'view', 'e', 100000, 'm')",
            [id],
        )
        .unwrap();
    }
    tx.commit().unwrap();
    let root = s.root();
    let first = root.join("1.thumb");
    std::fs::write(&first, &thumb).unwrap();
    for id in 2..=n {
        std::fs::hard_link(&first, root.join(format!("{id}.thumb"))).unwrap();
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Somebody writes into the library until `f` is through, as a sync does for a moment again and again.
fn while_written<T>(dir: &Path, f: impl FnOnce() -> T) -> T {
    let ((begun, wait), (done, until)) = (channel(), channel::<()>());
    std::thread::scope(|t| {
        t.spawn(move || {
            let mut s = Store::open(dir).unwrap();
            let tx = s.tx().unwrap();
            tx.execute("UPDATE docs SET keep = keep WHERE id = 1", [])
                .unwrap();
            begun.send(()).unwrap();
            let _ = until.recv();
            tx.commit().unwrap();
        });
        wait.recv().unwrap();
        let r = f();
        drop(done);
        r
    })
}

#[test]
fn a_sync_that_writes_does_not_stop_the_screen() {
    let queue = init();
    let base = std::env::temp_dir().join(format!("wp-busy-{}", util::unique()));
    let dir = base.join("data");
    library(&dir, 400);
    let s = Screen::start(&queue, &dir);
    *s.phone.net.lock().unwrap() = None;
    let ui = || s.ctl.app.global::<Ui>();
    s.until("all documents", |_| ui().get_doc_count() == 400);
    let count = |f: Filter| s.engine.store().unwrap().count(&f).unwrap() as i32;
    let tag = |id: i64| Filter {
        tags: vec![id],
        ..Default::default()
    };
    let (many, few) = (count(tag(3)), count(tag(30)));
    assert!(few > 0 && few < many && many < 400, "{few} {many}");

    while_written(&dir, || {
        s.longest.set(Duration::ZERO);
        // each of these is remembered in the library, which is not possible now
        ui().invoke_set_order(2);
        ui().invoke_set_remember(true);
        ui().invoke_set_metered(true);
        ui().set_labels_tab(0);
        ui().invoke_label_open(3);
        s.until("the documents of a label", |_| ui().get_doc_count() == many);
        ui().invoke_label_open(30);
        s.until("those of another one", |_| ui().get_doc_count() == few);
        ui().invoke_open_doc(3);
        s.until("a document", |_| !ui().get_doc_title().is_empty());
        ui().invoke_back();
        ui().invoke_go(Page::Settings);
        assert!(ui().get_metered(), "a setting counts at once");
        // far less than the 20 s it would wait for the library; the build machine may be slow
        assert!(s.longest.get() < Duration::from_secs(2), "{:?}", s.longest);
        let kept = s.engine.store().unwrap();
        assert!(!kept.flag("metered_files", false), "it cannot be there yet");
    });
    s.until("kept", |s| {
        let kept = s.engine.store().unwrap();
        kept.flag("metered_files", false)
            && (kept.get("filter")).is_some_and(|f| f.contains("[30]") && f.contains("Title"))
    });
    assert_eq!((ui().get_doc_count(), ui().get_filter_order()), (few, 2));
    let _ = std::fs::remove_dir_all(&base);
}

/// How long everything takes, for a look at it now and then:
/// `DOCS=10000 cargo test --release --test smooth -- --ignored --nocapture`
#[test]
#[ignore = "measures"]
fn measure() {
    let n = std::env::var("DOCS").map_or(10_000, |v| v.parse().unwrap());
    let queue = init();
    let base = std::env::temp_dir().join(format!("wp-smooth-{}", util::unique()));
    let dir = base.join("data");
    let t = Instant::now();
    library(&dir, n);
    println!("{n} documents made in {:.0} ms", ms(t.elapsed()));

    let t = Instant::now();
    let s = Screen::start(&queue, &dir);
    println!(
        "{:<44} {:>8.1} ms (with the first pictures)",
        "start",
        ms(t.elapsed())
    );
    *s.phone.net.lock().unwrap() = None;
    s.pump(1500);
    let ui = || s.ctl.app.global::<Ui>();

    let step = |what: &str, f: &dyn Fn(), done: &dyn Fn() -> bool| {
        s.longest.set(Duration::ZERO);
        s.busy.set(Duration::ZERO);
        let t = Instant::now();
        let at = Instant::now();
        f();
        let own = at.elapsed();
        s.longest.set(s.longest.get().max(own));
        s.busy.set(s.busy.get() + own);
        while !done() && t.elapsed() < Duration::from_secs(60) {
            s.pump_quietly(1);
        }
        let shown = t.elapsed();
        s.pump_quietly(400);
        println!(
            "{what:<44} longest {:>8.1} ms   in all {:>8.1} ms   there after {:>8.1} ms",
            ms(s.longest.get()),
            ms(s.busy.get()),
            ms(shown)
        );
    };
    let all = |k: i32| move || k == 0;
    step(
        "open Documents",
        &|| ui().invoke_go(Page::Documents),
        &all(0),
    );
    step("open Home", &|| ui().invoke_go(Page::Home), &all(0));
    step("open Labels", &|| ui().invoke_go(Page::Labels), &all(0));
    step("open Inbox", &|| ui().invoke_go(Page::Inbox), &all(0));
    let count = |f: Filter| s.engine.store().unwrap().count(&f).unwrap() as i32;
    let tagged = count(Filter {
        tags: vec![3],
        ..Default::default()
    });
    step(
        "tap a label",
        &|| {
            ui().set_labels_tab(0);
            ui().invoke_label_open(3)
        },
        &|| ui().get_doc_count() == tagged,
    );
    step(
        "all documents again",
        &|| ui().invoke_toggle_view(0),
        &|| ui().get_doc_count() == n as i32,
    );
    step("sort by title", &|| ui().invoke_set_order(2), &all(0));
    step("sort by date", &|| ui().invoke_set_order(0), &all(0));
    let found = count(Filter {
        text: "steuer 4711".into(),
        ..Default::default()
    });
    step(
        "search",
        &|| {
            ui().set_query("steuer 4711".into());
            ui().invoke_query_changed("steuer 4711".into());
        },
        &|| ui().get_doc_count() == found,
    );
    step(
        "search undone",
        &|| {
            ui().set_query("".into());
            ui().invoke_query_changed("".into());
        },
        &|| ui().get_doc_count() == n as i32,
    );
    step("open a document", &|| ui().invoke_open_doc(17), &|| {
        ui().get_doc_title().contains("17")
    });
    step("back to the list", &|| ui().invoke_back(), &all(0));
    step("a setting", &|| ui().invoke_set_metered(true), &all(0));
    step(
        "nothing new (as after each sync)",
        &|| s.ctl.refresh(),
        &all(0),
    );

    println!("\nwhile a sync writes:");
    let busy = |what: &str, f: &dyn Fn()| {
        while_written(&dir, || step(what, f, &all(0)));
        s.pump_quietly(300);
    };
    busy("tap a label", &|| ui().invoke_label_open(4));
    busy("sort by title", &|| ui().invoke_set_order(2));
    busy("a setting", &|| ui().invoke_set_metered(false));
    busy("open Documents", &|| ui().invoke_go(Page::Documents));
    busy("open a document", &|| ui().invoke_open_doc(18));
    s.ctl.back();
    let _ = std::fs::remove_dir_all(&base);
}
