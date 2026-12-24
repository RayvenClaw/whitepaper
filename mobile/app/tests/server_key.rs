//! Signing in where nothing but the server's key tells which server it is. Needs a real server without a phone port at
//! WHITEPAPER_E2E_URL (http://…, user admin, password WHITEPAPER_E2E_PASSWORD).
#[path = "../../core/tests/key/mod.rs"]
#[allow(dead_code)]
mod key;
#[allow(dead_code)]
mod screen;

use screen::{Screen, init};
use slint::ComponentHandle;
use whitepaper_app::{Page, Ui};
use whitepaper_mobile_core::{Store, door, util};

#[test]
fn the_user_compares_the_key_before_the_password_is_sent() {
    let url = std::env::var("WHITEPAPER_E2E_URL").unwrap_or_default();
    if !url.starts_with("http://") {
        eprintln!("skipped: WHITEPAPER_E2E_URL is not set to an http address");
        return;
    }
    let queue = init();
    let dir = std::env::temp_dir().join(format!("wp-key-{}", util::unique()));
    std::fs::create_dir_all(&dir).unwrap();
    let s = Screen::with_key(&queue, &dir, Some(key::Key::new()));
    let ui = || s.ctl.app.global::<Ui>();
    s.write("Server address", &url);
    s.write("User name", "admin");
    s.write(
        "Password",
        &std::env::var("WHITEPAPER_E2E_PASSWORD").unwrap(),
    );
    s.tap("Sign in");
    s.wait("Is this your server?");
    s.shot("52-server-key");
    s.narrow("52-server-key");
    s.stretched("52-server-key");
    s.tap("Cancel");
    s.pump(200);
    assert!(ui().get_page() == Page::Connect);
    assert!(Store::open(&dir).unwrap().get("token").is_none());
    s.tap("Sign in");
    s.wait("Is this your server?");
    s.tap("It is the same");
    s.until("signed in", |_| ui().get_page() == Page::Home);
    let st = Store::open(&dir).unwrap();
    let code = door::code_of(&st.get("door_key").unwrap());
    assert!(st.get("door").is_none() && st.get("door_code").is_none());
    ui().invoke_go(Page::Settings);
    s.wait("Protected from end to end");
    s.wait(&code);
    s.shot("53-protected");
    s.narrow("53-protected");
    let _ = std::fs::remove_dir_all(&dir);
}
