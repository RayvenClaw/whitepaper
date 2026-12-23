//! The second half of signing in where phones are paired: the code for the server, and its answer.
#[allow(dead_code)]
mod screen;

use screen::{Screen, init};
use slint::ComponentHandle;
use whitepaper_app::{Page, Ui};
use whitepaper_mobile_core::{Store, util};

#[test]
fn the_code_goes_to_the_server_and_its_answer_comes_back() {
    let queue = init();
    let base = std::env::temp_dir().join(format!("wp-pair-{}", util::unique()));
    let dir = base.join("data");
    std::fs::create_dir_all(&dir).unwrap();
    {
        // as after signing in
        let s = Store::open(&dir).unwrap();
        for (k, v) in [
            ("server", "https://paper.example.org"),
            ("user", "eva"),
            ("token", "tok"),
            ("door", "https://phone.example.org"),
            ("door_key", "00"),
            ("door_code", "4IE3UVUW3DX5X5PMLIQ3"),
            ("door_answer", "081795"),
        ] {
            s.set(k, v).unwrap();
        }
    }
    let s = Screen::start(&queue, &dir);
    let ui = || s.ctl.app.global::<Ui>();
    s.wait("not paired completely");
    s.tap("Finish pairing");
    s.wait("4IE3-UVUW-3DX5-X5PM-LIQ3");
    s.shot("50-pairing");
    s.narrow("50-pairing");
    s.stretched("50-pairing");
    assert!(!s.has("Password"));
    s.write("Number the server answers", "123 456");
    s.tap("Finish pairing");
    s.wait("do not go on");
    s.shot("51-pairing-wrong");
    assert!(ui().get_page() == Page::Connect);
    assert!(Store::open(&dir).unwrap().get("door_code").is_some());
    ui().set_pair_answer("".into());
    s.write("Number the server answers", "081 795");
    s.tap("Finish pairing");
    s.until("paired", |_| ui().get_page() == Page::Home);
    assert!(Store::open(&dir).unwrap().get("door_code").is_none());
    let _ = std::fs::remove_dir_all(&base);
}
