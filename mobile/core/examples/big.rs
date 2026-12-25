//! How long the phone's library takes with many documents: `cargo run --release --example big -- 20000`
use serde_json::json;
use std::time::Instant;
use whitepaper_mobile_core::{
    Store,
    store::{self, Filter, Order},
    util,
};

fn main() {
    let n: i64 = std::env::args()
        .nth(1)
        .and_then(|a| a.parse().ok())
        .unwrap_or(20_000);
    let dir = std::env::temp_dir().join(format!("wp-big-{}", util::unique()));
    let mut s = Store::open(&dir).unwrap();
    let time = |what: &str, f: &mut dyn FnMut()| {
        let t = Instant::now();
        f();
        println!("{what:<34} {:>7.1} ms", t.elapsed().as_secs_f64() * 1000.0);
    };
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
    time("store all", &mut || {
        let tx = s.tx().unwrap();
        for (kind, name, n) in [
            ("tags", "Tag", 60),
            ("correspondents", "Company", 200),
            ("document_types", "Type", 12),
            ("storage_paths", "Path", 5),
        ] {
            let l: Vec<_> = (1..=n)
                .map(|i| json!({"id": i, "name": format!("{name} {i}"), "is_inbox_tag": kind == "tags" && i == 60}))
                .collect();
            store::put_entities(&tx, kind, &l).unwrap();
        }
        for id in 1..=n {
            let w = |k: i64| words[((id * k) % 10) as usize];
            let text: String = (0..300)
                .map(|i| format!("{} {} ", w(i + 1), (id * i) % 5000))
                .collect();
            store::put_doc(&tx, &json!({"id": id, "title": format!("{} {} {id}", w(1), w(3)), "content": text, "created": format!("20{:02}-{:02}-11", id % 26, id % 12 + 1),
                "added": "2024-01-01T00:00:00Z", "modified": "m", "correspondent": id % 200 + 1, "document_type": id % 12 + 1, "storage_path": (id % 3 == 0).then_some(id % 5 + 1), "tags": [id % 60 + 1, id % 7 + 1], "notes": [], "custom_fields": [], "versions": [{"checksum": id.to_string()}]})).unwrap();
        }
        tx.commit().unwrap();
    });
    let all = Filter::default();
    time("list all", &mut || {
        assert_eq!(s.list(&all, 1_000_000, 0).unwrap().len() as i64, n)
    });
    time("search, common word", &mut || {
        println!(
            "{} hits",
            s.list(
                &Filter {
                    text: "rechnung".into(),
                    ..Default::default()
                },
                1_000_000,
                0
            )
            .unwrap()
            .len()
        )
    });
    time("search, two words", &mut || {
        println!(
            "{} hits",
            s.list(
                &Filter {
                    text: "steuer 4711".into(),
                    ..Default::default()
                },
                1_000_000,
                0
            )
            .unwrap()
            .len()
        )
    });
    time("filter by tag", &mut || {
        drop(
            s.list(
                &Filter {
                    tags: vec![3],
                    ..Default::default()
                },
                1_000_000,
                0,
            )
            .unwrap(),
        )
    });
    for (what, f) in [
        (
            "filter by correspondent",
            Filter {
                correspondent: Some(3),
                ..Default::default()
            },
        ),
        (
            "inbox",
            Filter {
                inbox: true,
                ..Default::default()
            },
        ),
        (
            "sort by title",
            Filter {
                order: Order::Title,
                ..Default::default()
            },
        ),
    ] {
        time(what, &mut || drop(s.list(&f, 1_000_000, 0).unwrap()));
    }
    time("counts", &mut || assert_eq!(s.counts().unwrap().docs, n));
    for kind in ["tags", "correspondents", "document_types", "storage_paths"] {
        time(&format!("{kind} with counts"), &mut || {
            drop(s.entities(kind).unwrap())
        });
    }
    time("wanted files", &mut || drop(s.wanted_files(true).unwrap()));
    time("one edit", &mut || s.edit_tags(5, &[9]).unwrap());
    std::fs::remove_dir_all(&dir).unwrap();
}
