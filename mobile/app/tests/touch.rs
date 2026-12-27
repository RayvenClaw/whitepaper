//! What fingers do besides tapping, and that everything is where it was left.
#[allow(dead_code)]
mod screen;

use screen::{
    HEIGHT, Screen, WIDTH, init,
    library::{library, with_files},
};
use slint::{ComponentHandle, Model};
use whitepaper_app::{Page, Panel, Sheet, Ui};
use whitepaper_mobile_core::{store::Filter, util};

/// How high something is on the screen, once it does not move any more.
fn y(s: &Screen, label: &str) -> f32 {
    s.settle();
    s.top_of(label).expect(label)
}

#[test]
fn fingers() {
    let queue = init();
    let base = std::env::temp_dir().join(format!("wp-touch-{}", util::unique()));
    let dir = base.join("data");
    library(&dir, 400);
    with_files(&dir, 400);
    let s = Screen::start(&queue, &dir);
    *s.phone.net.lock().unwrap() = None;
    let ui = || s.ctl.app.global::<Ui>();
    s.wait("400 Documents");
    let drawn = |s: &Screen| s.has("Page 1") && !s.has("Page 1, loading");
    let waiting = Filter {
        inbox: true,
        ..Default::default()
    };
    let inbox = |s: &Screen| s.engine.store().unwrap().count(&waiting).unwrap();

    // ---- a sheet goes when it is pulled down, not when it is only touched ----
    s.tap("Add");
    s.wait("Write a memo");
    let top = y(&s, "Add to your archive");
    s.drag((200.0, top), (200.0, top + 60.0));
    s.pump(300);
    assert_eq!(ui().get_sheet(), Sheet::Add);
    assert_eq!(y(&s, "Add to your archive"), top, "it goes back");
    s.drag((200.0, top), (200.0, top + 250.0));
    assert_eq!(ui().get_sheet(), Sheet::None);
    s.until("gone", |s| !s.has("Write a memo"));

    // ---- the inbox: pushed aside is done ----
    s.tap("Inbox");
    s.wait("Done with ");
    let docs: Vec<String> = (ui().get_inbox_docs().iter())
        .map(|d| d.title.to_string())
        .collect();
    assert_eq!((docs.len(), inbox(&s)), (10, 10));
    let row = y(&s, &docs[1]) + 60.0;
    s.drag((120.0, row), (180.0, row + 10.0));
    s.pump(500);
    assert_eq!(inbox(&s), 10, "not far enough");
    // scrolling with a crooked thumb is no push
    s.drag((120.0, row + 300.0), (300.0, row + 100.0));
    s.pump(500);
    assert_eq!((inbox(&s), ui().get_page()), (10, Page::Inbox));
    assert!(y(&s, &docs[1]) < row - 100.0, "it scrolled instead");
    // a mouse or pen in the air pushes nothing, and a click with it is a click
    s.hover((60.0, row), (330.0, row), true);
    s.hover((60.0, row), (330.0, row), false);
    s.pump(300);
    assert_eq!((inbox(&s), ui().get_page()), (10, Page::Inbox));
    s.tap_at(300.0, row);
    assert_eq!((inbox(&s), ui().get_page()), (10, Page::Document));
    s.ctl.back();
    s.tap("Home");
    s.hover((200.0, 200.0), (200.0, 600.0), true);
    assert_eq!(ui().get_toast(), "", "nobody asked for a sync");
    s.tap("Inbox");
    // a second finger further to the right is another one; at most it is a tap
    s.other_finger((60.0, row), (330.0, row));
    s.pump(500);
    assert_eq!(inbox(&s), 10);
    if ui().get_page() == Page::Document {
        s.ctl.back();
    }
    s.tap("Inbox");
    s.until("back at the top", |s| {
        s.find(&docs[0])
            .is_some_and(|e| e.absolute_position().y > 100.0)
    });
    s.pump(500);
    s.drag((120.0, row), (330.0, row + 10.0));
    s.until("done", |s| inbox(s) == 9 && !s.has(&docs[1]));
    assert!(s.has(&docs[0]) && s.has(&docs[2]));
    s.tap("Undo");
    s.until("back again", |s| inbox(s) == 10 && s.has(&docs[1]));
    s.tap(&format!("Done with {}", docs[1]));
    s.until("done with its mark", |s| inbox(s) == 9 && !s.has(&docs[1]));
    // a quick flick is enough
    let row = y(&s, &docs[2]) + 60.0;
    s.flick((120.0, row), (210.0, row));
    s.until("done as well", |s| inbox(s) == 8 && !s.has(&docs[2]));

    // ---- through the documents without going back to the list ----
    s.tap(&docs[0]);
    assert_eq!(ui().get_doc_title(), docs[0]);
    assert!(s.has("Page 1"), "its cover is there at once");
    s.until("page 1 drawn", drawn);
    let middle = HEIGHT as f32 / 2.0;
    s.drag((300.0, middle), (100.0, middle + 20.0));
    s.until("the next one", |_| ui().get_doc_title() == docs[3]);
    s.until("page 1 drawn", drawn);
    // reading on is not going on
    s.drag((300.0, middle + 200.0), (120.0, middle - 100.0));
    s.pump(600);
    assert_eq!(ui().get_doc_title(), docs[3]);
    let top = s.top_of("Page 1");
    assert!(top.is_none_or(|y| y < 0.0), "it scrolled instead: {top:?}");

    // two fingers that make it small and are lifted one after the other are no swipe either
    s.pinch((200.0, middle), 300.0, 60.0);
    s.other_finger((60.0, middle), (330.0, middle));
    s.pump(500);
    assert_eq!(
        (ui().get_doc_title(), ui().get_view_zoom()),
        (docs[3].as_str().into(), 1.0)
    );

    // ---- looked at closely, it is as sharp as the screen ----
    assert_eq!(ui().get_view_parts().row_count(), 0);
    s.double_tap(150.0, middle);
    s.until("drawn sharply", |_| ui().get_view_parts().row_count() > 0);
    assert!((ui().get_view_zoom() - 2.5).abs() < 0.01);
    let part = ui().get_view_parts().row_data(0).unwrap();
    let wide = part.picture.size().width as f32 / part.width;
    assert!(
        (wide - 2.5 * WIDTH as f32 * screen::SCALE).abs() < 3.0,
        "a page {wide} pixels wide"
    );
    // moved, and not to the next document
    s.drag((300.0, middle), (100.0, middle));
    s.pump(500);
    assert_eq!(ui().get_doc_title(), docs[3]);
    // the pages stay where they are while something else is looked at
    let page = format!("Page {}", ui().get_view_page());
    let was = y(&s, &page);
    s.tap("Details");
    s.wait("Correspondent: ");
    s.tap("Preview");
    s.pump(300);
    assert_eq!(y(&s, &page), was);
    // neither do they move while something is done with the document, nor does the page one does it on
    s.tap("More");
    s.wait("Read text again");
    // on a phone that is not as tall
    s.resize(WIDTH as f32, 600.0);
    let top = || s.ctl.app.global::<Panel>().get_top();
    s.drag((200.0, 500.0), (200.0, 450.0));
    s.pump(1000);
    s.settle();
    let seen = top();
    assert!(seen < 0.0, "there is something to scroll");
    s.tap("Similar documents");
    s.until("on top of it", |s| !s.has("Share link"));
    s.ctl.back();
    s.wait("Share link");
    s.pump(300);
    assert_eq!(top(), seen);
    s.resize(WIDTH as f32, HEIGHT as f32);
    s.ctl.back();
    assert_eq!(y(&s, &page), was);
    s.double_tap(150.0, middle);
    s.until("as before", |_| {
        ui().get_view_zoom() == 1.0 && ui().get_view_parts().row_count() == 0
    });
    // whenever its pictures come, it ends where it should, not only next to it
    for ms in 0..30 {
        s.touch_twice(150.0, middle);
        s.picture_after(ms);
        s.settle();
        let goal = if ms % 2 == 0 { 2.5 } else { 1.0 };
        assert_eq!(ui().get_view_zoom(), goal, "after {ms} ms");
    }
    s.ctl.back();
    assert_eq!(ui().get_page(), Page::Inbox);
    // whoever is quicker than the library changes the one that is open, not the one before
    let quick = ui().get_inbox_docs().row_data(0).unwrap();
    assert_eq!(quick.title, docs[0]);
    ui().invoke_open_doc(quick.id);
    ui().invoke_edit_doc();
    s.until("to be changed", |_| ui().get_page() == Page::Edit);
    assert_eq!(ui().get_edit_title(), docs[0]);
    s.ctl.back();
    s.ctl.back();
    assert_eq!(ui().get_page(), Page::Inbox);

    // ---- all documents: even the quickest thumb moves the list, and opens nothing ----
    s.tap("Documents");
    let first = ui().get_docs().row_data(0).unwrap().title;
    let at = y(&s, &first);
    s.flick((200.0, at + 90.0), (200.0, at + 50.0));
    s.pump(600);
    assert_eq!(ui().get_page(), Page::Documents);
    assert!(s.top_of(&first).is_none_or(|y| y < at - 25.0));
    s.tap("Documents");
    s.until("at the top", |s| s.top_of(&first) == Some(at));

    // ---- held to select, scrolled, and back to the top ----
    let row = at + 60.0;
    s.hold((150.0, row), 600);
    assert!(ui().get_ticking() && ui().get_ticked() == 1);
    assert_eq!(ui().get_page(), Page::Documents, "letting go opens nothing");
    s.tap(&ui().get_docs().row_data(1).unwrap().title);
    assert_eq!(ui().get_ticked(), 2);
    s.tap("Cancel");
    s.drag((200.0, 700.0), (200.0, 200.0));
    s.until("scrolled away", |s| s.find(&first).is_none());
    // somewhere else and back: as it was left, once it has come to rest
    s.until("the handle is gone", |s| !s.has("Scroll quickly"));
    let seen = s.labels();
    s.tap("Home");
    s.tap("Documents");
    s.until("as it was left", |s| s.labels() == seen);
    s.tap("Documents");
    s.until("at the top", |s| {
        s.find(&first).is_some() && y(s, &first) == at
    });

    // ---- moved to the trash, one and several, and taken back at once ----
    let all = Filter::default();
    let there = |s: &Screen| s.engine.store().unwrap().count(&all).unwrap();
    s.tap(&first);
    s.tap("Details");
    s.scroll_tap("Move to trash");
    s.wait("Move to trash?");
    s.tap("Move to trash");
    s.until("gone", |s| there(s) == 399 && ui().get_doc_count() == 399);
    s.wait("Moved to the trash.");
    s.tap("Undo");
    s.until("back", |s| there(s) == 400 && ui().get_doc_count() == 400);
    assert_eq!(ui().get_docs().row_data(0).unwrap().title, first);
    s.hold((150.0, at + 60.0), 600);
    s.tap(&ui().get_docs().row_data(1).unwrap().title);
    s.tap("Actions");
    s.scroll_tap("Move to trash");
    s.wait("Move 2 documents to the trash?");
    s.tap("Move to trash");
    s.until("both gone", |_| ui().get_doc_count() == 398);
    s.wait("2 documents moved to the trash.");
    assert!(!ui().get_ticking());
    s.tap("Undo");
    s.until("both back", |_| ui().get_doc_count() == 400);

    // ---- with the handle to the other end ----
    s.drag((200.0, 700.0), (200.0, 500.0));
    // it does not wait for anybody
    let from = s.top_of("Scroll quickly").expect("a handle") + 28.0;
    let x = WIDTH as f32 - 12.0;
    s.slide((x, from), (x, HEIGHT as f32), 10, 60);
    let last = ui().get_docs().row_data(399).unwrap().title;
    s.until("at the end", |s| s.find(&last).is_some());
    assert_eq!(ui().get_page(), Page::Documents);

    // ---- the settings are where they were when one comes back from a page of theirs ----
    s.tap("Settings");
    s.scroll_tap("Lists and start page");
    s.wait("Documents in lists");
    s.ctl.back();
    s.pump(400);
    assert!(s.find("Lists and start page").is_some());
    s.ctl.back();
    s.tap("Settings");
    s.wait("Sync now");
    let _ = std::fs::remove_dir_all(&base);
}
