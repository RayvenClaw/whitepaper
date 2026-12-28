//! The sync engine against a server that fails in every way a connection can.
mod key;
mod server;

use serde_json::{Value, json};
use server::Server;
use std::{path::PathBuf, sync::Arc, time::Duration};
use whitepaper_mobile_core::{
    Engine, Store,
    api::NetError,
    store::Filter,
    sync::{Connection, Outcome, Trust},
    util,
};

struct Phone {
    dir: PathBuf,
    e: Engine,
}
impl Drop for Phone {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

fn plain() -> Trust {
    Trust {
        plain: true,
        ..Default::default()
    }
}

const WIFI: Connection = Connection { free: true };
const MOBILE: Connection = Connection { free: false };

impl Phone {
    fn new() -> Phone {
        let dir = std::env::temp_dir().join(format!("wp-sync-{}", util::unique()));
        let mut e = Engine::new(&dir, Box::new(|_| {}));
        e.task_wait = Duration::from_millis(50);
        Phone { dir, e }
    }
    fn signed_in(s: &Server) -> Phone {
        let p = Phone::new();
        p.e.sign_in(&s.url, "eva", "right", Some("123456"), &plain())
            .unwrap();
        p
    }
    fn store(&self) -> Store {
        self.e.store().unwrap()
    }
    fn sync(&self) -> Outcome {
        self.e.sync(WIFI).unwrap()
    }
    fn titles(&self) -> Vec<String> {
        let mut t: Vec<String> = self
            .store()
            .list(&Filter::default(), 1000, 0)
            .unwrap()
            .into_iter()
            .map(|d| d.title)
            .collect();
        t.sort();
        t
    }
    fn queue(&self, content: &str) -> i64 {
        self.store()
            .enqueue(
                &mut format!("%PDF {content}").as_bytes(),
                &format!("{content}.pdf"),
                "application/pdf",
                None,
                &[],
            )
            .unwrap()
    }
    fn state(&self, id: i64) -> String {
        self.store().upload(id).unwrap().unwrap().state
    }
}

fn offline(o: Outcome) -> bool {
    matches!(o, Outcome::Failed(NetError::Offline(_)))
}

#[test]
fn signing_in() {
    let s = Server::start();
    let p = Phone::new();
    assert_eq!(p.e.sync(WIFI), Some(Outcome::NoServer));
    let r = |pw, code| p.e.sign_in(&s.url, "eva", pw, code, &plain());
    // the address is http://, which wants to be confirmed before the password is sent
    let unasked = p.e.sign_in(&s.url, "eva", "right", None, &Trust::default());
    assert_eq!(unasked, Err(NetError::Unencrypted));
    assert!(matches!(r("wrong", None), Err(NetError::SignIn(_))));
    assert_eq!(r("right", None), Err(NetError::CodeNeeded));
    assert!(matches!(
        r("right", Some("000000")),
        Err(NetError::SignIn(_))
    ));
    r("right", Some("123456")).unwrap();
    assert_eq!(p.store().get("token").as_deref(), Some("tok"));
    assert!(matches!(
        p.e.sign_in("http://127.0.0.1:9", "a", "b", None, &plain()),
        Err(NetError::Offline(_))
    ));
}

#[test]
fn signing_in_where_mutual_tls_does_not_get_through() {
    for (status, said) in [(0, None), (426, Some("Upgrade")), (502, Some("(502)"))] {
        let s = Server::start();
        s.state().upgrade = status;
        s.add(1, "One");
        let mut p = Phone::new();
        p.e.key = Some(key::Key::new());
        // still asked, as nothing else protects the password
        let r = |t: &Trust| p.e.sign_in(&s.url, "eva", "right", Some("123456"), t);
        assert_eq!(r(&Trust::default()), Err(NetError::Unencrypted));
        assert!(!s.state().log.iter().any(|l| l.contains("/api/token/")));
        r(&plain()).unwrap();
        // as before then, and the phone says why
        let note = p.store().get("door_note");
        assert_eq!(note.is_some(), said.is_some(), "{status}: {note:?}");
        assert!(said.is_none_or(|w| note.unwrap().contains(w)));
        assert_eq!(p.store().get("door_key"), None);
        assert_eq!(p.sync(), Outcome::Done);
        assert_eq!(p.titles(), ["One"]);
    }
}

#[test]
fn the_library_follows_the_server() {
    let s = Server::start();
    s.add(1, "One");
    s.add(2, "Two");
    let p = Phone::signed_in(&s);
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(p.titles(), ["One", "Two"]);
    let st = p.store();
    assert_eq!(
        st.count(&Filter {
            text: "content two".into(),
            ..Default::default()
        })
        .unwrap(),
        1
    );
    assert_eq!(
        std::fs::read(st.file(2, "view").unwrap()).unwrap(),
        s.state().files[&2]
    );

    // unchanged: no file and no text is asked for again
    s.state().log.clear();
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!((s.hits("preview"), s.hits("content")), (0, 0));

    // details changed, file not: asked for, but not transferred; one removed, one added, one new file
    {
        let mut x = s.state();
        x.docs.get_mut(&1).unwrap()["title"] = json!("Uno");
        x.docs.get_mut(&1).unwrap()["modified"] = json!("2025-05-05T00:00:00Z");
        x.docs.remove(&2);
    }
    s.add(3, "Three");
    let old = st.file(2, "view").unwrap();
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(p.titles(), ["Three", "Uno"]);
    assert!(!old.exists());
    // offline everything is still there
    s.state().down = true;
    assert!(offline(p.sync()));
    assert!(p.e.open(3).unwrap().is_file());
    assert_eq!(p.titles(), ["Three", "Uno"]);
}

#[test]
fn mobile_data_brings_details_but_no_files() {
    let s = Server::start();
    s.add(1, "One");
    let p = Phone::signed_in(&s);
    assert_eq!(p.e.sync(MOBILE), Some(Outcome::Done));
    assert_eq!(p.titles(), ["One"]);
    assert_eq!(s.hits("preview"), 0);
    // what the user opens is fetched all the same
    assert!(p.e.open(1).unwrap().is_file());
    p.store().set("metered_files", "1").unwrap();
    s.add(2, "Two");
    p.e.sync(MOBILE);
    assert!(p.store().file(2, "view").is_some());
}

#[test]
fn only_opened_and_marked_files() {
    let s = Server::start();
    for i in 1..=3 {
        s.add(i, &format!("D{i}"));
    }
    let p = Phone::signed_in(&s);
    p.store().set("keep", "opened").unwrap();
    p.sync();
    assert_eq!(p.store().counts().unwrap().files, 0);
    p.store().set_keep(2, true).unwrap();
    p.e.open(3).unwrap();
    p.sync();
    let st = p.store();
    assert_eq!(
        [1, 2, 3].map(|i| st.file(i, "view").is_some()),
        [false, true, true]
    );
}

#[test]
fn a_cut_download_goes_on_where_it_stopped() {
    let s = Server::start();
    s.add(1, "One");
    s.state().cut_file_at = Some(70_000);
    let p = Phone::signed_in(&s);
    assert!(offline(p.sync()));
    assert_eq!(p.store().file(1, "view"), None, "half a file is not a file");
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(s.hits("RESUMED 1"), 1);
    assert_eq!(
        std::fs::read(p.store().file(1, "view").unwrap()).unwrap(),
        s.state().files[&1]
    );
}

#[test]
fn a_file_replaced_during_a_cut_download_is_not_mixed() {
    let s = Server::start();
    s.add(1, "One");
    s.state().cut_file_at = Some(70_000);
    let p = Phone::signed_in(&s);
    p.sync();
    let new = format!("%PDF other {}", "y".repeat(150_000)).into_bytes();
    s.state().files.insert(1, new.clone());
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(
        std::fs::read(p.store().file(1, "view").unwrap()).unwrap(),
        new
    );
}

#[test]
fn a_damaged_file_is_fetched_again() {
    let s = Server::start();
    s.add(1, "One");
    s.state().damage = true;
    let p = Phone::signed_in(&s);
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(
        std::fs::read(p.store().file(1, "view").unwrap()).unwrap(),
        s.state().files[&1]
    );
    assert_eq!(s.hits("preview"), 2);
}

#[test]
fn a_document_missed_while_paging_is_not_removed() {
    let s = Server::start();
    s.add(1, "One");
    s.add(2, "Two");
    let p = Phone::signed_in(&s);
    p.sync();
    s.state().skip_in_list = Some(2);
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(p.titles(), ["One", "Two"]);
}

#[test]
fn an_emptied_server_does_not_empty_the_phone() {
    let s = Server::start();
    for i in 1..=40 {
        s.add(i, &format!("D{i}"));
    }
    let p = Phone::signed_in(&s);
    p.sync();
    // set up anew: number 1 is a different document now
    s.state().docs.clear();
    s.add(1, "Other");
    s.state().docs.get_mut(&1).unwrap()["added"] = json!("2026-01-01T00:00:00Z");
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(p.titles().len(), 40);
    assert!(!p.titles().contains(&"Other".to_string()));
    assert_eq!(Engine::held(&p.store()), Some((40, 40)));
    // uploads still go
    let id = p.queue("new");
    p.sync();
    assert_eq!(p.state(id), "done");
    assert_eq!(p.titles().len(), 40);
    // the user decides to follow the server
    p.store().set("follow_server", "1").unwrap();
    p.sync();
    assert_eq!(p.titles(), ["Other", "new.pdf"]);
    assert_eq!(Engine::held(&p.store()), None);
}

#[test]
fn queued_offline_sent_once_there_is_a_connection() {
    let s = Server::start();
    let p = Phone::signed_in(&s);
    s.state().down = true;
    let (a, b) = (p.queue("a"), p.queue("b"));
    assert!(offline(p.sync()));
    assert_eq!(
        (p.state(a).as_str(), p.state(b).as_str()),
        ("waiting", "waiting")
    );
    s.state().down = false;
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!((p.state(a).as_str(), p.state(b).as_str()), ("done", "done"));
    assert_eq!(p.titles(), ["a.pdf", "b.pdf"]);
    assert_eq!(std::fs::read_dir(p.dir.join("uploads")).unwrap().count(), 0);
}

#[test]
fn a_lost_answer_does_not_upload_twice() {
    let s = Server::start();
    let p = Phone::signed_in(&s);
    s.state().lose_upload_answer = true;
    let id = p.queue("a");
    assert!(offline(p.sync()));
    assert_eq!(p.state(id), "waiting");
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(p.state(id), "done");
    assert_eq!(s.hits("post_document"), 1);
    assert_eq!(s.state().docs.len(), 1);
}

#[test]
fn a_lost_answer_while_the_server_is_still_reading_does_not_upload_twice() {
    let s = Server::start();
    let p = Phone::signed_in(&s);
    {
        let mut x = s.state();
        x.lose_upload_answer = true;
        x.slow_tasks = true;
    }
    let id = p.queue("a");
    p.sync();
    p.sync();
    assert_eq!(p.state(id), "processing");
    assert_eq!(s.hits("post_document"), 1);
    // the server cannot read it after all
    {
        let mut x = s.state();
        x.tasks[0].2 = "FAILURE".into();
        x.tasks[0].3 = json!("damaged PDF");
    }
    p.sync();
    let u = p.store().upload(id).unwrap().unwrap();
    assert_eq!(
        (u.state.as_str(), u.message.as_deref()),
        ("failed", Some("damaged PDF"))
    );
    assert!(u.path.is_file(), "a failed upload keeps its file");
}

#[test]
fn ended_while_sending() {
    let s = Server::start();
    let p = Phone::signed_in(&s);
    let id = p.queue("a");
    // what the database looks like when Android ends the app here
    p.store().upload_sending(id).unwrap();
    assert_eq!(p.state(id), "sending");
    let again = Engine::new(&p.dir, Box::new(|_| {}));
    assert_eq!(again.sync(WIFI), Some(Outcome::Done));
    assert_eq!(p.state(id), "done");
    assert_eq!(s.state().docs.len(), 1);
}

#[test]
fn a_refused_file_does_not_hold_up_the_others() {
    let s = Server::start();
    let p = Phone::signed_in(&s);
    let (a, b) = (p.queue("a"), p.queue("b"));
    s.state().refuse_upload = Some((
        400,
        json!({"document": ["File type application/x not supported"]}),
    ));
    assert_eq!(p.sync(), Outcome::Done);
    let u = p.store().upload(a).unwrap().unwrap();
    assert_eq!(
        (u.state.as_str(), u.message.as_deref()),
        ("failed", Some("File type application/x not supported"))
    );
    assert_eq!(p.state(b), "done");
    p.sync();
    assert_eq!(p.state(a), "failed", "not tried again on its own");
    p.store().upload_again(a).unwrap();
    p.sync();
    assert_eq!(p.state(a), "done");
    // trouble on the server's side: later
    let c = p.queue("c");
    s.state().refuse_upload = Some((503, json!({"detail": "busy"})));
    p.sync();
    assert_eq!(p.state(c), "waiting");
    assert!(p.store().upload(c).unwrap().unwrap().next_try > util::unix_now());
}

#[test]
fn a_file_the_server_has_is_not_sent() {
    let s = Server::start();
    let p = Phone::signed_in(&s);
    let a = p.queue("a");
    p.sync();
    let b = p.queue("a");
    assert_ne!(a, b);
    p.sync();
    let u = p.store().upload(b).unwrap().unwrap();
    assert_eq!(
        (u.state.as_str(), u.doc, u.message.as_deref()),
        ("done", Some(1), Some("Already in the library"))
    );
    assert_eq!(s.hits("post_document"), 1);
}

#[test]
fn a_revoked_token_keeps_everything() {
    let s = Server::start();
    s.add(1, "One");
    let p = Phone::signed_in(&s);
    p.sync();
    s.state().signed_out = true;
    let (a, b) = (p.queue("a"), p.queue("b"));
    p.store().add_note(1, "hello").unwrap();
    assert!(matches!(p.sync(), Outcome::Failed(NetError::SignIn(_))));
    assert!(p.store().flag("signed_out", false));
    assert_eq!(
        (p.state(a).as_str(), p.state(b).as_str(), p.titles().len()),
        ("waiting", "waiting", 1)
    );
    p.e.sign_in(&s.url, "eva", "right", Some("123456"), &plain())
        .unwrap();
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(
        (p.state(a).as_str(), p.state(b).as_str(), p.titles().len()),
        ("done", "done", 3)
    );
    assert_eq!(s.state().docs[&1]["notes"][0]["note"], "hello");
}

#[test]
fn edits_from_two_places_both_survive() {
    let s = Server::start();
    s.add(1, "One");
    let p = Phone::signed_in(&s);
    p.sync();
    s.state().down = true;
    let mut st = p.store();
    st.edit_tags(1, &[2]).unwrap();
    st.edit_fields(
        1,
        json!({"created": "2020-02-02"})
            .as_object()
            .unwrap()
            .clone(),
    )
    .unwrap();
    st.add_note(1, "from the phone").unwrap();
    // meanwhile, elsewhere
    {
        let mut x = s.state();
        x.docs.get_mut(&1).unwrap()["title"] = json!("Changed on the server");
        x.docs.get_mut(&1).unwrap()["tags"] = json!([1]);
        x.down = false;
    }
    assert_eq!(p.sync(), Outcome::Done);
    let d = st.detail(1).unwrap().unwrap();
    assert_eq!(
        (
            d.doc.title.as_str(),
            d.doc.created.as_str(),
            d.doc.tags,
            d.doc.pending
        ),
        ("Changed on the server", "2020-02-02", vec![1, 2], false)
    );
    assert_eq!(d.notes.len(), 1);
    assert_eq!(s.state().docs[&1]["title"], "Changed on the server");
}

#[test]
fn a_note_is_not_added_twice() {
    let s = Server::start();
    s.add(1, "One");
    let p = Phone::signed_in(&s);
    p.sync();
    let mut st = p.store();
    st.add_note(1, "once").unwrap();
    // sent, but the app was ended before the answer came
    st.edit_tried(st.edits(None).unwrap()[0].id).unwrap();
    s.state().docs.get_mut(&1).unwrap()["notes"] =
        json!([{"note": "once", "created": util::now()}]);
    p.sync();
    assert_eq!(s.state().docs[&1]["notes"].as_array().unwrap().len(), 1);
    assert!(st.edits(None).unwrap().is_empty());
}

#[test]
fn a_deletion_is_taken_back_wherever_it_has_got_to() {
    let s = Server::start();
    for (id, t) in [(1, "One"), (2, "Two"), (3, "Three"), (4, "Four")] {
        s.add(id, t);
    }
    let p = Phone::signed_in(&s);
    p.sync();
    let mut st = p.store();
    // still here: the server never hears of it
    st.delete_doc(1).unwrap();
    p.e.undelete(&[1]).unwrap();
    assert_eq!(s.hits("/api/trash/"), 0);
    // two are in the trash, and it is not known whether the third is, because no answer came
    st.delete_doc(2).unwrap();
    st.delete_doc(3).unwrap();
    p.sync();
    assert_eq!(p.titles(), ["Four", "One"]);
    assert_eq!(s.state().trash.len(), 2);
    st.delete_doc(4).unwrap();
    st.edit_tried(st.edits(None).unwrap()[0].id).unwrap();
    p.e.undelete(&[2, 3, 4]).unwrap();
    assert!(s.state().trash.is_empty() && st.edits(None).unwrap().is_empty());
    p.sync();
    assert_eq!(p.titles(), ["Four", "One", "Three", "Two"]);
    // without a connection it stays in the trash, and the user is told
    st.delete_doc(2).unwrap();
    p.sync();
    s.state().down = true;
    assert!(p.e.undelete(&[2]).is_err());
}

#[test]
fn a_sync_asked_for_while_the_library_is_taken_comes_later() {
    let s = Server::start();
    s.add(1, "One");
    let p = Phone::signed_in(&s);
    p.sync();
    s.add(2, "Two");
    let ms = std::time::Duration::from_millis;
    std::thread::scope(|t| {
        t.spawn(|| p.e.exclusive(|| std::thread::sleep(ms(300))));
        std::thread::sleep(ms(100));
        // asked twice, as the app and Android's job may do; one of them does it
        let (a, b) = (t.spawn(|| p.e.sync(WIFI)), t.spawn(|| p.e.sync(WIFI)));
        std::thread::sleep(ms(50));
        assert_eq!(p.titles(), ["One"], "it waits");
        let done = [a.join().unwrap(), b.join().unwrap()];
        assert!(done.contains(&Some(Outcome::Done)), "{done:?}");
    });
    assert_eq!(p.titles(), ["One", "Two"]);
}

/// The undo comes at any moment of the sync that sends the deletion: before it, while it is sent, or while the list is read.
#[test]
fn a_deletion_is_taken_back_while_it_is_sent() {
    let s = Server::start();
    for (id, t) in [(1, "One"), (2, "Two"), (3, "Three")] {
        s.add(id, t);
    }
    let p = Phone::signed_in(&s);
    p.sync();
    for ms in (0..60).step_by(2) {
        p.store().delete_doc(2).unwrap();
        std::thread::scope(|t| {
            t.spawn(|| p.e.sync(WIFI));
            std::thread::sleep(std::time::Duration::from_millis(ms));
            p.e.undelete(&[2]).unwrap();
            // as the app does it: if one is running still, that one goes round once more
            p.e.sync(WIFI);
        });
        assert!(s.state().docs.contains_key(&2), "on the server, {ms} ms");
        assert_eq!(p.titles(), ["One", "Three", "Two"], "after {ms} ms");
    }
}

#[test]
fn a_refused_edit_is_reported_and_undone() {
    let s = Server::start();
    s.add(1, "One");
    s.add(2, "Two");
    let p = Phone::signed_in(&s);
    p.sync();
    let mut st = p.store();
    s.state().refuse_patch = true;
    st.edit_fields(1, json!({"title": "Mine"}).as_object().unwrap().clone())
        .unwrap();
    st.delete_doc(2).unwrap();
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(
        p.titles(),
        ["One"],
        "the refused edit is undone, the next one went through"
    );
    assert!(
        st.notices().unwrap()[0].1.contains("permission"),
        "{:?}",
        st.notices()
    );
    assert!(!s.state().docs.contains_key(&2));
}

#[test]
fn a_failed_backup_of_the_server_is_told_once() {
    let s = Server::start();
    let p = Phone::signed_in(&s);
    let run = |id: i64, status: &str| json!({"last_run": {"id": id, "status": status, "error": "disk full"}});
    let told = |v: Value, superuser: bool| {
        let account = json!({"user": {"is_superuser": superuser}});
        let mut st = s.state();
        st.answers.insert("GET /api/ui_settings/".into(), account);
        st.answers.insert("GET /api/backup/".into(), v);
        drop(st);
        assert_eq!(p.sync(), Outcome::Done);
        p.store().notices().unwrap().len()
    };
    assert_eq!(told(run(1, "failed"), false), 0, "not theirs to mend");
    assert_eq!(told(run(1, "success"), true), 0);
    assert_eq!(told(run(2, "failed"), true), 1);
    assert_eq!(told(run(2, "failed"), true), 1);
    assert_eq!(told(run(3, "partial"), true), 2);
    assert!(p.store().notices().unwrap()[0].1.contains("disk full"));
}

#[test]
fn asking_for_a_sync_during_a_sync_runs_one_more() {
    let s = Server::start();
    let p = Arc::new(Phone::signed_in(&s));
    s.state().slow_tasks = true;
    p.queue("a");
    let t = {
        let p = p.clone();
        std::thread::spawn(move || {
            // many at once: one of them does all the work
            let hs: Vec<_> = (0..8)
                .map(|_| {
                    let p = p.clone();
                    std::thread::spawn(move || p.e.sync(WIFI).is_some())
                })
                .collect();
            hs.into_iter()
                .map(|h| h.join().unwrap())
                .filter(|x| *x)
                .count()
        })
    };
    assert!(t.join().unwrap() >= 1);
    assert_eq!(s.hits("post_document"), 1);
    assert!(!p.e.progress().running);
}

#[test]
fn signing_out_erases_the_phone() {
    let s = Server::start();
    s.add(1, "One");
    let p = Phone::signed_in(&s);
    p.sync();
    p.e.sign_out().unwrap();
    assert_eq!(p.titles().len(), 0);
    assert_eq!(p.e.sync(WIFI), Some(Outcome::NoServer));
}

#[test]
fn another_account_is_noticed() {
    let s = Server::start();
    s.add(1, "One");
    let p = Phone::signed_in(&s);
    p.sync();
    assert!(!p.e.is_other_library(&s.url, "eva").unwrap());
    assert!(
        !p.e.is_other_library(&format!("{}/", s.url), " eva ")
            .unwrap()
    );
    assert!(p.e.is_other_library(&s.url, "tom").unwrap());
    assert!(
        p.e.is_other_library("https://elsewhere.example", "eva")
            .unwrap()
    );
}

#[test]
fn an_edit_the_server_chokes_on_does_not_stop_everything() {
    let s = Server::start();
    s.add(1, "One");
    s.add(2, "Two");
    let p = Phone::signed_in(&s);
    p.sync();
    let mut st = p.store();
    let title = |t: &str| json!({"title": t}).as_object().unwrap().clone();
    st.edit_fields(1, title("Mine")).unwrap();
    st.edit_tags(1, &[2]).unwrap();
    st.edit_fields(2, title("Zwei")).unwrap();
    let up = p.queue("a");
    s.add(3, "Three");
    s.state().broken = vec!["PATCH /api/documents/1/".into()];
    assert!(
        matches!(p.sync(), Outcome::Failed(NetError::Refused(500, _))),
        "and it is said"
    );
    assert_eq!(p.state(up), "done");
    assert_eq!(s.state().docs[&2]["title"], "Zwei");
    assert!(st.file(3, "view").is_some());
    // kept, in order, and still shown
    let kinds: Vec<String> = st
        .edits(None)
        .unwrap()
        .into_iter()
        .map(|e| e.kind)
        .collect();
    assert_eq!(kinds, ["patch", "tags"]);
    assert_eq!(st.detail(1).unwrap().unwrap().doc.title, "Mine");
    s.state().broken.clear();
    assert_eq!(p.sync(), Outcome::Done);
    let d = s.state().docs[&1].clone();
    assert_eq!(
        (d["title"].clone(), d["tags"].clone()),
        (json!("Mine"), json!([2]))
    );
}

#[test]
fn one_unreadable_file_does_not_stop_the_others() {
    let s = Server::start();
    for i in 1..=4 {
        s.add(i, &format!("D{i}"));
    }
    s.state().broken = vec!["/documents/3/preview/".into(), "/documents/4/thumb/".into()];
    let p = Phone::signed_in(&s);
    p.sync();
    let st = p.store();
    assert_eq!(
        [1, 2, 3, 4].map(|i| st.file(i, "view").is_some()),
        [true, true, false, true]
    );
    // but a server that fails for everything is not asked hundreds of times
    for i in 5..=40 {
        s.add(i, &format!("D{i}"));
    }
    s.state().broken = vec!["/preview/".into()];
    s.state().log.clear();
    p.sync();
    assert!(s.hits("/preview/") <= 5, "{}", s.hits("/preview/"));
}

#[test]
fn a_broken_task_list_does_not_stop_the_library() {
    let s = Server::start();
    let p = Phone::signed_in(&s);
    let id = p.queue("a");
    s.state().slow_tasks = true;
    s.add(1, "One");
    s.state().broken = vec!["/api/tasks/".into()];
    p.sync();
    assert_eq!(p.state(id), "processing");
    assert!(p.store().file(1, "view").is_some());
}

#[test]
fn signing_out_during_a_download_leaves_no_file() {
    let s = Server::start();
    s.add(1, "One");
    let p = Arc::new(Phone::signed_in(&s));
    p.e.sync(MOBILE);
    s.state().slow_file = Some(1);
    let q = p.clone();
    let t = std::thread::spawn(move || q.e.open(1).is_ok());
    std::thread::sleep(Duration::from_millis(400));
    p.e.sign_out().unwrap();
    assert!(!t.join().unwrap());
    let left: Vec<_> = std::fs::read_dir(&p.dir)
        .unwrap()
        .flatten()
        .filter(|e| e.path().is_dir())
        .flat_map(|e| std::fs::read_dir(e.path()).unwrap().flatten())
        .map(|e| e.path())
        .collect();
    assert!(left.is_empty(), "{left:?}");
    assert_eq!(p.store().counts().unwrap().bytes, 0);
}

#[test]
fn a_new_tag_can_be_used_at_once() {
    let s = Server::start();
    s.add(1, "One");
    let p = Phone::signed_in(&s);
    p.sync();
    let id = p.e.create("tags", " Garden ").unwrap();
    let mut st = p.store();
    assert!(
        st.entities("tags")
            .unwrap()
            .iter()
            .any(|e| e.id == id && e.name == "Garden")
    );
    st.edit_tags(1, &[id]).unwrap();
    assert_eq!(p.sync(), Outcome::Done);
    assert_eq!(s.state().docs[&1]["tags"], json!([id]));
    assert!(matches!(
        p.e.create("tags", "Tax"),
        Err(NetError::Refused(400, _))
    ));
    s.state().down = true;
    assert!(matches!(
        p.e.create("tags", "Later"),
        Err(NetError::Offline(_))
    ));
}
