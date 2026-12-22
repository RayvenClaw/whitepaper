//! How long the phone's library takes with many documents: `cargo run --release --example big -- 20000`
use serde_json::json;
use std::time::Instant;
use whitepaper_mobile_core::{
    Store,
    store::{self, Filter},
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
        let tags: Vec<_> = (1..=60)
            .map(|i| json!({"id": i, "name": format!("Tag {i}")}))
            .collect();
        store::put_entities(&tx, "tags", &tags).unwrap();
        for id in 1..=n {
            let w = |k: i64| words[((id * k) % 10) as usize];
            let text: String = (0..300)
                .map(|i| format!("{} {} ", w(i + 1), (id * i) % 5000))
                .collect();
            store::put_doc(&tx, &json!({"id": id, "title": format!("{} {} {id}", w(1), w(3)), "content": text, "created": format!("20{:02}-{:02}-11", id % 26, id % 12 + 1),
                "added": "2024-01-01T00:00:00Z", "modified": "m", "correspondent": id % 200, "tags": [id % 60 + 1, id % 7 + 1], "notes": [], "custom_fields": [], "versions": [{"checksum": id.to_string()}]})).unwrap();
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
    time("counts", &mut || assert_eq!(s.counts().unwrap().docs, n));
    time("tags with counts", &mut || {
        drop(s.entities("tags").unwrap())
    });
    time("wanted files", &mut || drop(s.wanted_files(true).unwrap()));
    time("one edit", &mut || s.edit_tags(5, &[9]).unwrap());
    std::fs::remove_dir_all(&dir).unwrap();
}
