//! The app as a user meets it: real screens, real library, a server that comes and goes.
#[allow(dead_code)]
mod screen;
#[allow(dead_code)]
#[path = "../../core/tests/server/mod.rs"]
mod server;

use screen::{Screen, init};
use server::Server;
use slint::{ComponentHandle, Model};
use std::path::PathBuf;
use whitepaper_app::{Page, Ui, phone::Event};
use whitepaper_mobile_core::{scan::PdfWriter, sync::Connection, util};

const WIFI: Option<Connection> = Some(Connection { free: true });

fn pdf(pages: usize) -> Vec<u8> {
    let mut w = PdfWriter::new(vec![]).unwrap();
    for n in 0..pages {
        let img = image::RgbImage::from_fn(600, 850, |x, y| {
            let line = (80..780).contains(&y)
                && y % 30 < 9
                && (60..540 - (y / 30 * 37) % 200).contains(&x)
                && x % 23 > 3;
            image::Rgb(if line {
                [50, 50, 55]
            } else if y < 40 {
                [11, 60 + n as u8 * 12, 106]
            } else {
                [255; 3]
            })
        });
        w.page(&img.into()).unwrap();
    }
    w.finish().unwrap()
}

fn photo() -> Vec<u8> {
    use imageproc::geometric_transformations::*;
    let sheet = image::RgbImage::from_fn(800, 1130, |x, y| {
        let line =
            y % 40 > 28 && (80..720).contains(&x) && (100..1030).contains(&y) && (x / 9) % 5 != 0;
        image::Rgb(if line { [40, 40, 45] } else { [236, 233, 225] })
    });
    let p = Projection::from_control_points(
        [(0.0, 0.0), (799.0, 0.0), (799.0, 1129.0), (0.0, 1129.0)],
        [
            (216.0, 192.0),
            (1020.0, 272.0),
            (960.0, 1440.0),
            (120.0, 1344.0),
        ],
    )
    .unwrap();
    let mut out = image::RgbImage::new(1200, 1600);
    warp_into(
        &sheet,
        p,
        Interpolation::Bilinear,
        Border::Constant(image::Rgb([90, 70, 55])),
        &mut out,
    );
    let mut b = vec![];
    out.write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
        &mut b, 90,
    ))
    .unwrap();
    b
}

#[test]
fn a_day_with_the_app() {
    let queue = init();
    let base = std::env::temp_dir().join(format!("wp-ui-{}", util::unique()));
    let dir: PathBuf = base.join("data");
    std::fs::create_dir_all(base.join("auto")).unwrap();
    let srv = Server::start();
    let titles = [
        "Electricity bill 2026",
        "Rental agreement",
        "Insurance policy with a very long title that does not fit",
        "Tax assessment",
        "Invoice bicycle",
        "Vaccination record",
        "Contract internet",
        "Payslip November",
        "Warranty washing machine",
        "Letter from school",
    ];
    for (i, t) in titles.iter().enumerate() {
        let id = i as i64 + 1;
        srv.add(id, t);
        let mut s = srv.state();
        let f = pdf(1 + i % 3 * 6);
        let d = s.docs.get_mut(&id).unwrap();
        d["tags"] = serde_json::json!(if i % 2 == 0 { vec![1, 2] } else { vec![2] });
        if i % 3 != 1 {
            d["correspondent"] = serde_json::json!(1);
            d["document_type"] = serde_json::json!(1);
        }
        d["created"] = serde_json::json!(format!("2026-11-{:02}", 28 - i));
        d["versions"][0]["checksum"] = serde_json::json!(server::sha(&f));
        d["page_count"] = serde_json::json!(1 + i % 3 * 6);
        s.files.insert(id, f);
    }

    {
        let t = image::RgbImage::from_fn(250, 350, |x, y| {
            image::Rgb(if y % 14 < 4 && (30..200).contains(&x) && y > 40 {
                [90; 3]
            } else {
                [255; 3]
            })
        });
        let mut b = std::io::Cursor::new(vec![]);
        t.write_to(&mut b, image::ImageFormat::Png).unwrap();
        srv.state().thumb = Some(b.into_inner());
    }

    srv.state().views = vec![
        serde_json::json!({"id": 1, "name": "Inbox", "sort_field": "created", "sort_reverse": true, "filter_rules": [{"rule_type": 5, "value": "true"}]}),
        serde_json::json!({"id": 2, "name": "Bicycle", "sort_field": "title", "sort_reverse": true, "filter_rules": [{"rule_type": 0, "value": "bicycle"}]}),
        serde_json::json!({"id": 3, "name": "Amount over 100", "sort_field": "created", "sort_reverse": true, "filter_rules": [{"rule_type": 36, "value": "over 100"}]}),
    ];

    // ---- a library that cannot be opened, until it can ----
    std::fs::create_dir_all(dir.join("library.db")).unwrap();
    let s = Screen::start(&queue, &dir);
    let ui = || s.ctl.app.global::<Ui>();
    s.wait("unable to open");
    s.shot("00-trouble");
    s.narrow("00-trouble");
    s.stretched("00-trouble");
    s.tap("Try again");
    s.pump(100);
    assert!(!ui().get_trouble().is_empty());
    std::fs::remove_dir(dir.join("library.db")).unwrap();
    // coming back from the system's settings is enough
    whitepaper_app::ctl::event(Event::Resumed);
    s.until("opened", |s| {
        s.ctl.app.global::<Ui>().get_trouble().is_empty()
    });

    // ---- signing in ----
    s.shot("01-connect");
    s.narrow("01-connect");
    s.stretched("01-connect");
    s.tap("Sign in");
    s.wait("not a valid address");
    s.write("Server address", &srv.url);
    s.write("User name", "eva");
    s.write("Password", "wrong");
    s.tap("Sign in");
    s.wait("Connect without encryption?");
    s.shot("02-no-encryption");
    s.tap("Continue");
    s.wait("User name or password is not right.");
    s.write("Password", "right");
    s.tap("Sign in");
    s.tap("Continue");
    s.wait("Two-factor code");
    s.write("Two-factor code", "123456");
    s.shot("03-code");
    s.narrow("03-code");
    s.tap("Sign in");
    s.tap("Continue");
    s.wait("10 Documents");
    s.until("sync done", |s| {
        s.engine.store().unwrap().counts().unwrap().files == 10 && !s.engine.progress().running
    });
    s.wait("5 Inbox");
    s.pump(300);
    s.shot("04a-home");
    s.narrow("04a-home");
    s.stretched("04a-home");
    s.tap("Documents");
    s.wait("10 documents");
    assert_eq!(ui().get_password(), "", "the password is not kept");
    s.pump(300);
    s.shot("04-documents");
    s.narrow("04-documents");
    s.stretched("04-documents");

    // ---- pulling down syncs; a short pull or one further down the list does not ----
    let requests = || srv.state().log.len();
    let quiet = requests();
    s.drag((200.0, 300.0), (200.0, 360.0));
    s.drag((200.0, 700.0), (200.0, 300.0));
    s.drag((200.0, 300.0), (200.0, 460.0));
    s.pump(700);
    assert_eq!(requests(), quiet, "no sync was asked for");
    s.drag((200.0, 300.0), (200.0, 800.0));
    s.pump(700);
    for tab in ["Documents", "Home", "Inbox"] {
        s.tap(tab);
        s.pump(400);
        let before = requests();
        s.pull();
        s.until("synced", |s| {
            requests() > before && !s.engine.progress().running
        });
    }
    s.tap("Documents");

    // ---- the menu of the app's icon ----
    s.tap("Filter");
    s.ctl.event(Event::Shortcut("search".into()));
    s.pump(50);
    assert!(ui().get_sheet() == whitepaper_app::Sheet::None);
    s.ctl.event(Event::Shortcut("scan".into()));
    s.until("scan page", |s| {
        s.ctl.app.global::<Ui>().get_page() == Page::Scan
    });
    s.ctl.back();
    s.tap("Documents");
    s.wait("10 documents");

    // ---- searching and filtering, without a connection ----
    *s.phone.net.lock().unwrap() = None;
    srv.state().down = true;
    s.write("Search documents", "washing");
    s.wait("1 document");
    s.pump(100);
    s.shot("05-search");
    s.write("Search documents", "zzz");
    s.wait("0 documents");
    s.tap("Clear search");
    s.wait("10 documents");
    s.tap("Filter");
    s.wait("Filter documents");
    s.pump(300);
    s.tap("Tags");
    s.wait("Inbox");
    s.tap("Inbox");
    s.shot("06-pick-tags");
    s.tap("Apply");
    s.wait("5 documents");
    s.tap("Last 7 days");
    s.wait("0 documents");
    s.tap("Last 7 days");
    s.wait("5 documents");
    let day = |field: &str, title: &str, day: &str| {
        s.tap(field);
        s.until("calendar", |s| s.find("Next month").is_some());
        // from whatever month it opens at
        for _ in 0..40 {
            if s.has(title) {
                break;
            }
            let shown = ui().get_calendar_title().to_string();
            let key = |t: &str| {
                let (m, y) = t.split_once(' ').unwrap();
                let n = [
                    "January",
                    "February",
                    "March",
                    "April",
                    "May",
                    "June",
                    "July",
                    "August",
                    "September",
                    "October",
                    "November",
                    "December",
                ]
                .iter()
                .position(|x| *x == m)
                .unwrap();
                y.parse::<usize>().unwrap() * 12 + n
            };
            s.tap(if key(&shown) > key(title) {
                "Previous month"
            } else {
                "Next month"
            });
        }
        s.tap(day);
    };
    day("From", "November 2026", "2026-11-25");
    s.wait("2 documents");
    s.shot("07-filter");
    s.narrow("07-filter");
    s.stretched("07-filter");
    s.tap("Clear all filters");
    s.wait("10 documents");
    assert_eq!(ui().get_filter_from(), "");
    s.tap("Remember filters");
    s.tap("Tags");
    s.tap("Tax");
    s.tap("Apply");
    s.tap("Done");
    s.until("kept for the next start", |s| {
        s.engine
            .store()
            .unwrap()
            .get("filter")
            .is_some_and(|f| f.contains("[2]"))
    });
    s.tap("Filter");
    s.pump(300);
    s.tap("Remember filters");
    s.tap("Clear all filters");
    s.tap("Done");
    s.tap("Sort");
    s.pump(300);
    s.shot("07a-sort");
    s.tap("Sort by Title");
    s.until("sorted", |s| {
        s.labels()
            .iter()
            .find(|l| titles.contains(&l.as_str()))
            .is_some_and(|l| l == "Contract internet")
    });
    s.tap("Sort");
    s.tap("Sort by Date");

    // ---- saved views ----
    s.tap("View");
    s.pump(300);
    s.shot("07b-views");
    s.tap("View Bicycle");
    s.wait("1 document");
    // it is sorted by title, so that is what stands above, and not a month
    assert_eq!(ui().get_docs().row_data(0).unwrap().head, "I");
    s.tap("View");
    // only the server can tell what is in this one, and it did so with the sync
    s.tap("View Amount over 100");
    s.wait("2 documents");
    assert!(srv.hits("custom_fields__icontains=over") > 0);
    s.tap("View");
    s.tap("View all documents");
    s.wait("10 documents");
    s.tap("Home");
    s.tap("Open view Bicycle");
    s.wait("1 document");
    assert_eq!(ui().get_page(), Page::Documents);

    // ---- labels ----
    s.tap("Labels");
    s.wait("Tax");
    s.shot("07c-labels");
    s.narrow("07c-labels");
    s.tap("Tax");
    s.wait("10 documents");
    s.tap("View");
    s.tap("View all documents");

    // ---- the inbox, worked through ----
    s.tap("Inbox");
    s.wait("Done with Electricity bill 2026");
    s.pump(200);
    s.shot("07d-inbox");
    s.narrow("07d-inbox");
    s.stretched("07d-inbox");
    s.tap("Electricity bill 2026");
    s.until("page 1 drawn", |s| {
        s.has("Page 1") && !s.has("Page 1, loading")
    });
    s.shot("07e-inbox-document");
    s.tap("Done, remove from inbox");
    s.until("back in the inbox", |s| {
        s.ctl.app.global::<Ui>().get_page() == Page::Inbox
    });
    s.until("one less", |s| {
        s.ctl.app.global::<Ui>().get_inbox_count() == 4
    });
    s.tap("Undo");
    s.until("back again", |s| {
        s.ctl.app.global::<Ui>().get_inbox_count() == 5
    });
    s.tap("Done with Electricity bill 2026");
    s.until("one less", |s| {
        s.ctl.app.global::<Ui>().get_inbox_count() == 4
    });
    s.tap("Documents");
    s.wait("10 documents");

    // ---- reading ----
    s.tap("Rental agreement");
    s.until("page 1 drawn", |s| {
        s.has("Page 1") && !s.has("Page 1, loading")
    });
    s.shot("08-document");
    let before = ui().get_view_pages();
    assert_eq!(before.row_count(), 7);
    s.wait("Page 1 of 7");
    s.tap("Next page");
    s.wait("Page 2 of 7");
    s.tap("Previous page");
    s.wait("Page 1 of 7");
    s.drag((200.0, 700.0), (200.0, 200.0));
    s.until("a later page drawn", |s| {
        s.ctl
            .app
            .global::<Ui>()
            .get_view_pages()
            .row_data(2)
            .unwrap()
            .ready
    });
    assert!(
        !ui().get_view_pages().row_data(6).unwrap().ready,
        "pages far away are not drawn"
    );
    // double tap zooms in
    s.double_tap(200.0, 400.0);
    assert_eq!(ui().get_view_zoom(), 2.5);
    s.pump(300);
    s.shot("09-zoomed");
    s.double_tap(200.0, 400.0);
    assert_eq!(ui().get_view_zoom(), 1.0);
    // two fingers; the gesture counts from where it is recognised, at a distance of about 100
    s.pinch((200.0, 400.0), 80.0, 240.0);
    assert!(
        (ui().get_view_zoom() - 2.42).abs() < 0.1,
        "{}",
        ui().get_view_zoom()
    );
    s.pinch((200.0, 400.0), 300.0, 60.0);
    assert_eq!(ui().get_view_zoom(), 1.0);
    s.tap("Share");
    s.until("handed over", |s| {
        s.phone.handed_over.lock().unwrap().is_some()
    });
    let (f, name, share) = s.phone.handed_over.lock().unwrap().clone().unwrap();
    assert!(share && f.starts_with(dir.join("share")) && name == "2.pdf");

    s.tap("Content");
    s.wait("content of Rental agreement");

    // ---- editing without a connection ----
    s.tap("Details");
    s.wait("Title: Rental agreement");
    s.shot("10-details");
    s.narrow("10-details");
    s.stretched("10-details");
    s.tap("Edit");
    s.write("Title", "Rental agreement, flat 4");
    s.tap("Date");
    s.wait("November 2026");
    s.shot("10a-calendar");
    s.narrow("10a-calendar");
    s.stretched("10a-calendar");
    s.ctl.back();
    day("Date", "October 2026", "2026-10-01");
    s.tap("Tags");
    s.wait("Inbox");
    s.tap("Inbox");
    s.tap("Apply");
    s.shot("11-edit");
    s.narrow("11-edit");
    s.stretched("11-edit");
    s.tap("Back");
    s.wait("Discard your changes?");
    s.tap("Cancel");
    s.tap("Save");
    s.wait("Title: Rental agreement, flat 4");
    s.ctl.back();
    // its new date moved it to the end of the list
    s.write("Search documents", "flat 4");
    s.wait("1 document");
    s.pump(100);
    s.shot("12-edited-offline");
    s.tap("Clear search");
    assert!(
        s.phone.scheduled.lock().unwrap().0,
        "a background job is waiting for a connection"
    );

    // ---- scanning without a connection ----
    s.tap("Add");
    s.pump(300);
    s.shot("12a-add");
    s.tap("Scan document");
    s.until("scan page", |s| {
        s.ctl.app.global::<Ui>().get_page() == Page::Scan
    });
    s.pump(300);
    s.shot("13-scan-empty");
    *s.phone.photo.lock().unwrap() = Some(photo());
    s.tap("Scan document");
    s.wait("Save 1 page");
    s.tap("Next page");
    s.wait("Page 2");
    s.until("previews", |s| {
        s.ctl
            .app
            .global::<Ui>()
            .get_scan_pages()
            .iter()
            .all(|p| p.ready)
    });
    s.shot("14-scan");
    s.narrow("14-scan");
    s.stretched("14-scan");
    s.tap("Page 1");
    s.until("photo shown", |s| s.has("Top left corner"));
    s.pump(100);
    let c0 = ui().get_corners().row_data(0).unwrap();
    assert!(
        (c0.x - 0.18).abs() < 0.02 && (c0.y - 0.12).abs() < 0.02,
        "the sheet was found: {c0:?}"
    );
    s.shot("15-corners");
    s.narrow("15-corners");
    s.stretched("15-corners");
    let h = s.find("Top left corner").unwrap();
    let at = (
        h.absolute_position().x + 28.0,
        h.absolute_position().y + 28.0,
    );
    s.drag(at, (at.0 - 30.0, at.1 - 40.0));
    let c1 = ui().get_corners().row_data(0).unwrap();
    assert!(c1.x < c0.x - 0.04 && c1.y < c0.y - 0.04, "{c0:?} -> {c1:?}");
    s.tap("Find sheet");
    s.until("found again", |s| {
        (s.ctl
            .app
            .global::<Ui>()
            .get_corners()
            .row_data(0)
            .unwrap()
            .x
            - c0.x)
            .abs()
            < 0.001
    });
    s.tap("Result");
    s.tap("B/W");
    s.until("result", |s| s.ctl.app.global::<Ui>().get_corner_ready());
    s.shot("16-result");
    s.narrow("16-result");
    s.tap("Smooth out creases");
    s.until("smoothed result", |s| {
        s.ctl.app.global::<Ui>().get_corner_ready()
    });
    s.shot("16-smooth");
    // the photo as it is keeps its creases
    s.tap("Photo");
    s.until("photo", |s| s.ctl.app.global::<Ui>().get_corner_ready());
    assert!(!s.has("Smooth out creases"));
    s.tap("B/W");
    s.until("result", |s| s.ctl.app.global::<Ui>().get_corner_ready());
    assert!(ui().get_corner_smooth());
    // turned, then moved behind the other page
    s.tap("Turn page");
    s.until("turned result", |s| {
        s.ctl.app.global::<Ui>().get_corner_ready()
    });
    let turned = ui().get_corner_result().size();
    assert!(
        turned.width > turned.height,
        "lying on its side: {turned:?}"
    );
    for _ in 0..3 {
        s.tap("Turn page");
    }
    s.tap("Move page to the back");
    s.until("moved", |s| {
        s.ctl.app.global::<Ui>().get_corner_number() == 2
    });
    s.tap("Move page to the front");
    s.until("moved back", |s| {
        s.ctl.app.global::<Ui>().get_corner_number() == 1
    });
    s.tap("Done");
    s.until("scan page", |s| {
        s.ctl.app.global::<Ui>().get_page() == Page::Scan
    });
    // two pages too many, both taken before the scanner was closed
    *s.phone.more_photos.lock().unwrap() = 1;
    s.tap("Next page");
    s.wait("Save 4 pages");
    *s.phone.more_photos.lock().unwrap() = 0;
    for (page, left) in [("Page 4", "Save 3 pages"), ("Page 3", "Save 2 pages")] {
        s.until("taken over", |s| !s.ctl.app.global::<Ui>().get_scan_busy());
        s.tap(page);
        s.wait("Remove page");
        s.tap("Remove page");
        s.wait("Remove this page?");
        s.tap("Remove");
        s.wait(left);
    }
    s.write("Document title", "Doctor's letter");
    day("Date", "December 2026", "2026-12-01");
    assert_eq!(ui().get_scan_date(), "2026-12-01");
    s.tap("Save 2 pages");
    s.wait("Doctor's letter: Waiting");
    s.shot("17-uploads-waiting");
    s.narrow("17-uploads-waiting");
    s.stretched("17-uploads-waiting");
    s.tap("Open Doctor's letter");
    s.until("queued file is shown", |s| {
        s.has("Page 1") && !s.has("Page 1, loading")
    });
    s.tap("Back");
    *s.phone.files.lock().unwrap() =
        vec![("notes.pdf".into(), pdf(2)), ("empty.pdf".into(), vec![])];
    s.tap("Add files");
    s.wait("notes.pdf: Waiting");
    s.wait("empty.pdf");

    // ---- the connection returns ----
    srv.state().down = false;
    *s.phone.net.lock().unwrap() = WIFI;
    s.ctl.event(Event::Network);
    s.wait("Doctor's letter: In the library");
    s.wait("notes.pdf: In the library");
    s.shot("18-uploads-done");
    {
        let st = srv.state();
        assert_eq!(st.docs[&2]["title"], "Rental agreement, flat 4");
        assert_eq!(st.docs[&2]["created"], "2026-10-01");
        assert_eq!(st.docs[&2]["tags"], serde_json::json!([2, 1]));
        assert!(st.docs.values().any(|d| d["title"] == "Doctor's letter"));
    }
    s.until("nothing left to do", |s| {
        *s.phone.scheduled.lock().unwrap() == (false, false)
    });

    // ---- a tag that does not exist yet ----
    s.ctl.back();
    s.tap("Documents");
    s.tap("Tax assessment");
    s.tap("Edit");
    s.tap("Tags");
    s.write("Search", "Garden");
    s.shot("18a-create");
    *s.phone.net.lock().unwrap() = None;
    s.tap("Create Garden");
    s.wait("needs a connection");
    *s.phone.net.lock().unwrap() = WIFI;
    s.tap("Create Garden");
    s.until("made and chosen", |s| {
        s.labels().iter().any(|l| l == "Garden") && ui().get_pick_new().is_empty()
    });
    s.tap("Apply");
    s.wait("Garden");
    s.tap("Save");
    s.until("on the server", |_| {
        srv.state().docs[&4]["tags"]
            .as_array()
            .unwrap()
            .contains(&serde_json::json!(50))
    });
    s.ctl.back();

    // ---- settings, dark ----
    s.tap("Settings");
    s.wait("eva on");
    s.shot("19-settings");
    s.narrow("19-settings");
    s.stretched("19-settings");
    s.scroll_tap("Dark");
    s.pump(100);
    s.shot("20-settings-dark");
    s.ctl.back();
    s.tap("Home");
    s.pump(200);
    s.shot("21a-home-dark");
    s.tap("Documents");
    s.pump(200);
    s.shot("21-documents-dark");

    // ---- the same documents as pages beside each other ----
    s.tap("Settings");
    s.scroll_tap("Light");
    s.ctl.back();
    s.tap("Documents");
    s.tap("Show as pages");
    s.pump(400);
    let first = |i: usize| ui().get_docs().row_data(i).unwrap().title.to_string();
    let (a, b) = (s.find(&first(0)).unwrap(), s.find(&first(1)).unwrap());
    let (a, b) = (a.absolute_position(), b.absolute_position());
    assert!(a.y == b.y && a.x < b.x, "side by side: {a:?} {b:?}");
    s.shot("21b-pages");
    s.narrow("21b-pages");
    s.stretched("21b-pages");
    s.hold((a.x + 60.0, a.y + 60.0), 600);
    assert!(ui().get_ticking() && ui().get_ticked() == 1);
    s.tap(&first(1));
    assert_eq!(ui().get_ticked(), 2);
    s.tap("Cancel");
    s.tap(&first(1));
    s.until("opened", |_| ui().get_page() == Page::Document);
    assert_eq!(ui().get_doc_title(), first(1).as_str());
    s.ctl.back();
    s.tap("Show as a list");
    s.wait("Show as pages");

    // ---- what the licences want said ----
    s.tap("Settings");
    s.scroll_tap("About");
    s.wait("ABSOLUTELY NO WARRANTY");
    s.shot("21c-about");
    s.narrow("21c-about");
    s.tap("Licence");
    s.wait("GNU GENERAL PUBLIC LICENSE");
    s.shot("21d-licence");
    s.narrow("21d-licence");
    s.ctl.back();
    s.tap("Works of others");
    s.wait("notices.py");
    s.ctl.back();
    assert_eq!(ui().get_page(), Page::About);
    s.ctl.back();
    s.ctl.back();

    // ---- backup, encrypted; then a new phone without a server ----
    s.tap("Settings");
    s.scroll_tap("Backup");
    s.write("Passphrase", "correct horse");
    s.tap("Back up now");
    s.wait("Last backup");
    s.shot("22-backup");
    s.narrow("22-backup");
    s.stretched("22-backup");
    s.tap("Weekly");
    s.wait("Folder");
    s.until("scheduled", |s| s.phone.scheduled.lock().unwrap().1);
    let left = whitepaper_app::ctl::background(&s.engine, &*s.phone);
    assert!(!left);
    assert_eq!(std::fs::read_dir(base.join("auto")).unwrap().count(), 1);
    whitepaper_app::ctl::background(&s.engine, &*s.phone);
    assert_eq!(
        std::fs::read_dir(base.join("auto")).unwrap().count(),
        1,
        "not due again"
    );
    s.ctl.back();
    s.until("the message is gone", |s| {
        s.ctl.app.global::<Ui>().get_toast().is_empty()
    });
    s.scroll_tap("Sign out and erase this phone's copy");
    s.wait("Sign out?");
    assert!(!s.has("lost for good"), "everything is on the server");
    s.tap("Cancel");
    s.ctl.back();
    s.tap("Add");
    s.tap("Scan document");
    s.until("scan page", |s| {
        s.ctl.app.global::<Ui>().get_page() == Page::Scan
    });
    s.pump(300);
    s.tap("Scan document");
    s.wait("Save 1 page");
    s.ctl.back();
    s.tap("Settings");
    s.scroll_tap("Sign out and erase this phone's copy");
    s.wait("lost for good: 1 scanned page.");
    s.tap("Sign out");
    s.wait("Server address");
    assert_eq!(s.engine.store().unwrap().counts().unwrap().docs, 0);
    srv.state().down = true;
    s.tap("Restore a backup instead");
    s.wait("Encrypted backup");
    s.write("Passphrase", "wrong");
    s.shot("23-passphrase");
    s.tap("Restore");
    s.wait("not right");
    s.write("Passphrase", "correct horse");
    s.tap("Restore");
    s.wait("12 Documents");
    s.wait("not connected to a server");
    s.pump(200);
    s.shot("24-restored");
    s.tap("Documents");
    s.tap("Electricity bill 2026");
    s.until("page 1 drawn", |s| {
        s.has("Page 1") && !s.has("Page 1, loading")
    });
    s.ctl.back();

    // ---- signing in again; the server has lost everything ----
    srv.state().down = false;
    srv.state().docs.clear();
    s.tap("Home");
    s.tap("Sign in");
    s.write("Password", "right");
    s.write("User name", "eva");
    s.tap("Sign in");
    s.tap("Continue");
    s.write("Two-factor code", "123456");
    s.tap("Sign in");
    s.tap("Continue");
    s.wait("Follow server");
    s.wait("12 Documents");
    s.shot("25-held");
    s.narrow("25-held");
    s.tap("Follow server");
    s.tap("Remove them");
    s.wait("0 Documents");
    s.wait("Start with a scan");

    // ---- back leaves the app only from the first screen ----
    s.tap("Settings");
    s.ctl.back();
    assert_eq!(ui().get_page(), Page::Home);
    s.ctl.back();
    assert_eq!(*s.phone.left.lock().unwrap(), 1);
    let _ = std::fs::remove_dir_all(&base);
}
