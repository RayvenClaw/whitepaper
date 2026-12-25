//! A made-up library: many documents, without a server they came from.
use serde_json::json;
use std::path::Path;
use whitepaper_mobile_core::{Store, compose, render, store};

/// `n` documents, every fortieth of them in the inbox.
pub fn library(dir: &Path, n: i64) {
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

/// Every document gets a file of several pages, and a picture of the first one.
pub fn with_files(dir: &Path, n: i64) {
    let text: String = (1..=140)
        .map(|i| format!("## Item {i}\nThe quick brown fox jumps over the lazy dog, {i} times.\n"))
        .collect();
    let pdf = compose::memo(&compose::Memo {
        title: "Rental agreement".into(),
        line: "24 Dec 2026".into(),
        text,
        ..Default::default()
    })
    .unwrap();
    let root = Store::open(dir).unwrap().root();
    std::fs::write(root.join("1.view"), pdf).unwrap();
    let v = render::Viewer::open(&root.join("1.view"), "application/pdf").unwrap();
    let i = image::DynamicImage::ImageRgba8(v.render(0, 500).unwrap()).into_rgb8();
    let _ = std::fs::remove_file(root.join("1.thumb"));
    i.save_with_format(root.join("1.thumb"), image::ImageFormat::Png)
        .unwrap();
    for id in 2..=n {
        for kind in ["view", "thumb"] {
            let to = root.join(format!("{id}.{kind}"));
            let _ = std::fs::remove_file(&to);
            std::fs::hard_link(root.join(format!("1.{kind}")), to).unwrap();
        }
    }
}
