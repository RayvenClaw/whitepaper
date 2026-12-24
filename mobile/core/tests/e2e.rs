//! Against a real whitepaper server; skipped unless WHITEPAPER_E2E_URL is set (user admin, password
//! WHITEPAPER_E2E_PASSWORD). Leaves a backup of the phone in WHITEPAPER_E2E_BACKUP for `whitepaper import`.
mod key;

use serde_json::json;
use std::{sync::atomic::AtomicBool, time::Duration};
use whitepaper_mobile_core::{
    Engine,
    api::NetError,
    backup,
    store::Filter,
    sync::{Connection, Outcome, Trust},
    util,
};

const WIFI: Connection = Connection { free: true };

/// As the app does it: asks for what it wants to have confirmed, which over http is the server's key.
fn sign_in(e: &Engine, url: &str, password: &str) {
    let mut trust = Trust::default();
    loop {
        match e.sign_in(url, "admin", password, None, &trust) {
            Err(NetError::Key(k)) if trust.key.is_none() => trust.key = Some(k),
            Err(NetError::Unencrypted) if !trust.plain => trust.plain = true,
            r => return r.unwrap(),
        }
    }
}

/// A page with real words, so that the server's text recognition has something to find.
fn paper() -> Vec<u8> {
    let font = std::fs::read("/usr/share/fonts/truetype/dejavu/DejaVuSans.ttf")
        .expect("fonts-dejavu-core");
    let font = ab_glyph::FontVec::try_from_vec(font).unwrap();
    let mut sheet = image::RgbImage::from_pixel(1240, 1754, image::Rgb([240, 238, 230]));
    for (i, line) in [
        "Stadtwerke Musterstadt",
        "Rechnung Nummer 4711",
        "Strom und Wasser 2026",
        "Betrag 123,45 EUR",
    ]
    .iter()
    .enumerate()
    {
        imageproc::drawing::draw_text_mut(
            &mut sheet,
            image::Rgb([25, 25, 30]),
            120,
            160 + 130 * i as i32,
            64.0,
            &font,
            line,
        );
    }
    let to = [
        (330.0, 260.0),
        (1500.0, 340.0),
        (1420.0, 1950.0),
        (210.0, 1860.0),
    ];
    let p = imageproc::geometric_transformations::Projection::from_control_points(
        [(0.0, 0.0), (1239.0, 0.0), (1239.0, 1753.0), (0.0, 1753.0)],
        to,
    )
    .unwrap();
    let mut photo = image::RgbImage::new(1800, 2200);
    imageproc::geometric_transformations::warp_into(
        &sheet,
        p,
        imageproc::geometric_transformations::Interpolation::Bilinear,
        imageproc::geometric_transformations::Border::Constant(image::Rgb([80, 60, 45])),
        &mut photo,
    );
    let mut b = vec![];
    photo
        .write_with_encoder(image::codecs::jpeg::JpegEncoder::new_with_quality(
            &mut b, 92,
        ))
        .unwrap();
    b
}

#[test]
fn a_phone_and_a_real_server() {
    let Ok(url) = std::env::var("WHITEPAPER_E2E_URL") else {
        eprintln!("skipped: WHITEPAPER_E2E_URL is not set");
        return;
    };
    let password = std::env::var("WHITEPAPER_E2E_PASSWORD").unwrap();
    let dir = std::env::temp_dir().join(format!("wp-e2e-{}", util::unique()));
    let mut e = Engine::new(&dir, Box::new(|_| {}));
    e.key = Some(key::Key::new());
    e.task_wait = Duration::from_secs(120);
    sign_in(&e, &url, &password);
    let mut s = e.store().unwrap();

    // scan offline, then deliver
    let photo = dir.join("photo.jpg");
    std::fs::write(&photo, paper()).unwrap();
    s.add_scan_photo(&photo, None, None).unwrap();
    s.add_scan_photo(&photo, None, None).unwrap();
    let mut second = s.scan_pages().unwrap()[1].clone();
    second.look = whitepaper_mobile_core::scan::Look::BlackWhite;
    s.set_scan_page(&second).unwrap();
    let up = s.save_scan("Stromrechnung", &Default::default()).unwrap();
    let mut text = format!("Notiz über Gärten {}", util::unique()).into_bytes();
    let up2 = s
        .enqueue(&mut text.as_slice(), "Notiz.txt", "text/plain", None, &[])
        .unwrap();
    assert_eq!(e.sync(WIFI), Some(Outcome::Done));
    let u = s.upload(up).unwrap().unwrap();
    assert_eq!(u.state, "done", "{:?}", u.message);
    assert_eq!(s.upload(up2).unwrap().unwrap().state, "done");
    let id = u.doc.unwrap();
    let d = s.detail(id).unwrap().unwrap();
    assert_eq!((d.doc.title.as_str(), d.pages), ("Stromrechnung", Some(2)));
    // both the colour and the black-and-white page were read
    for w in ["Stadtwerke", "4711", "123,45"] {
        assert!(
            d.content.matches(w).count() >= 2,
            "{w} not found twice in: {}",
            d.content
        );
    }
    let find = |q: &str| {
        s.list(
            &Filter {
                text: q.into(),
                ..Default::default()
            },
            10,
            0,
        )
        .unwrap()
        .len()
    };
    assert!(find("stadtwerke 4711") >= 1);
    assert!(find("garten") >= 1);
    let view =
        whitepaper_mobile_core::render::Viewer::open(&s.file(id, "view").unwrap(), "").unwrap();
    assert_eq!(view.pages(), 2);
    assert!(s.file(id, "thumb").is_some());
    assert!(
        whitepaper_mobile_core::render::thumbnail(&s.file(id, "thumb").unwrap(), 200)
            .unwrap()
            .width()
            <= 200
    );

    // the same file again is recognised by the server's checksum
    let again = s
        .enqueue(&mut text.as_slice(), "Notiz.txt", "text/plain", None, &[])
        .unwrap();
    e.sync(WIFI);
    assert_eq!(
        s.upload(again).unwrap().unwrap().message.as_deref(),
        Some("Already in the library")
    );
    text.push(b'!');

    // what is known already goes along with the file
    let c = e.connect().unwrap();
    let new = |kind: &str| {
        c.post(
            &format!("/api/{kind}/"),
            &json!({"name": format!("Neu {}", util::unique())}),
        )
        .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let about = whitepaper_mobile_core::store::About {
        tags: vec![new("tags"), new("tags")],
        correspondent: Some(new("correspondents")),
        document_type: Some(new("document_types")),
        created: Some("2019-07-05".into()),
    };
    let mut body = format!("Mit Angaben {}", util::unique()).into_bytes();
    let up3 = s
        .enqueue_about(
            &mut body.as_slice(),
            "Angaben.txt",
            "text/plain",
            None,
            &about,
        )
        .unwrap();
    body.clear();
    assert_eq!(e.sync(WIFI), Some(Outcome::Done));
    let id3 = s.upload(up3).unwrap().unwrap().doc.unwrap();
    let v = c.get(&format!("/api/documents/{id3}/"), &[]).unwrap();
    let got = v["tags"].as_array().unwrap();
    // the server may add its inbox tag
    assert!(
        about.tags.iter().all(|t| got.contains(&json!(t))),
        "{got:?}"
    );
    assert_eq!(
        (
            v["correspondent"].as_i64(),
            v["document_type"].as_i64(),
            v["created"].as_str()
        ),
        (about.correspondent, about.document_type, Some("2019-07-05"))
    );

    // edits
    let c = e.connect().unwrap();
    let name = |n: &str| format!("{n} {}", util::unique());
    let tag = c
        .post("/api/tags/", &json!({"name": name("Steuer")}))
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let corr = c
        .post("/api/correspondents/", &json!({"name": name("Stadtwerke")}))
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    s.edit_tags(id, &[tag]).unwrap();
    s.edit_fields(
        id,
        json!({"title": "Strom 2026", "correspondent": corr, "created": "2026-11-30"})
            .as_object()
            .unwrap()
            .clone(),
    )
    .unwrap();
    s.add_note(id, "bezahlt").unwrap();
    c.patch(
        &format!("/api/documents/{id}/"),
        &json!({"archive_serial_number": util::unix_now() % 1_000_000}),
    )
    .unwrap();
    assert_eq!(e.sync(WIFI), Some(Outcome::Done));
    assert_eq!(s.notices().unwrap(), []);
    let v = c.get(&format!("/api/documents/{id}/"), &[]).unwrap();
    assert_eq!(
        (
            v["title"].as_str(),
            v["tags"].clone(),
            v["correspondent"].as_i64()
        ),
        (Some("Strom 2026"), json!([tag]), Some(corr))
    );
    assert_eq!(v["notes"][0]["note"], "bezahlt");
    let d = s.detail(id).unwrap().unwrap();
    assert_eq!(
        (d.doc.created.as_str(), d.doc.pending, d.doc.asn.is_some()),
        ("2026-11-30", false, true)
    );

    // turning the pages on the server changes the file: the phone follows
    let before = util::sha256_file(&s.file(id, "view").unwrap()).unwrap();
    c.post(
        "/api/documents/bulk_edit/",
        &json!({"documents": [id], "method": "rotate", "parameters": {"degrees": 90}}),
    )
    .unwrap();
    std::thread::sleep(Duration::from_secs(2));
    e.sync(WIFI);
    assert_ne!(
        util::sha256_file(&s.file(id, "view").unwrap()).unwrap(),
        before
    );

    // deleting
    let gone = s.upload(up2).unwrap().unwrap().doc.unwrap();
    if std::env::var_os("WHITEPAPER_E2E_KEEP").is_none() {
        s.delete_doc(gone).unwrap();
        e.sync(WIFI);
        assert!(c.get(&format!("/api/documents/{gone}/"), &[]).is_err());
    }

    if let Some(p) = std::env::var_os("WHITEPAPER_E2E_BACKUP") {
        s.enqueue(
            &mut &b"noch nicht gesendet"[..],
            "Wartet.txt",
            "text/plain",
            None,
            &[],
        )
        .unwrap();
        let f = std::fs::File::create(&p).unwrap();
        let (sum, _) = backup::write(
            &mut s,
            f,
            Some("phone-pass"),
            &AtomicBool::new(false),
            &|_, _| {},
        )
        .unwrap();
        assert_eq!((sum.without_file, sum.uploads), (0, 1));
        backup::verify(std::fs::File::open(&p).unwrap(), Some("phone-pass")).unwrap();
    }
    std::fs::remove_dir_all(&dir).unwrap();
}

/// Every rule of saved views the phone applies itself must select what the server selects.
#[test]
fn saved_views_match_the_server() {
    let Ok(url) = std::env::var("WHITEPAPER_E2E_URL") else {
        eprintln!("skipped: WHITEPAPER_E2E_URL is not set");
        return;
    };
    let password = std::env::var("WHITEPAPER_E2E_PASSWORD").unwrap();
    let dir = std::env::temp_dir().join(format!("wp-views-{}", util::unique()));
    let mut e = Engine::new(&dir, Box::new(|_| {}));
    e.key = Some(key::Key::new());
    e.task_wait = Duration::from_secs(120);
    sign_in(&e, &url, &password);
    let mut s = e.store().unwrap();
    let c = e.connect().unwrap();
    let make = |kind: &str, mut b: serde_json::Value| {
        b["name"] = json!(format!(
            "{} {}",
            b["name"].as_str().unwrap(),
            util::unique()
        ));
        c.post(&format!("/api/{kind}/"), &b).unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let tags: Vec<i64> = (0..3)
        .map(|i| make("tags", json!({"name": "T", "is_inbox_tag": i == 0})))
        .collect();
    let corr: Vec<i64> = (0..2)
        .map(|_| make("correspondents", json!({"name": "C"})))
        .collect();
    let types: Vec<i64> = (0..2)
        .map(|_| make("document_types", json!({"name": "D"})))
        .collect();
    let paths: Vec<i64> = (0..2)
        .map(|i| {
            make(
                "storage_paths",
                json!({"name": "P", "path": format!("p{i}/{{{{title}}}}")}),
            )
        })
        .collect();
    let field = make(
        "custom_fields",
        json!({"name": "F", "data_type": "integer"}),
    );
    let mut ups = vec![];
    for i in 0..8 {
        let text = format!(
            "Brief {i} {} {}",
            if i % 2 == 0 { "Strom 100%" } else { "Wasser" },
            util::unique()
        );
        ups.push(
            s.enqueue(
                &mut text.as_bytes(),
                &format!("v{i}.txt"),
                "text/plain",
                Some(&format!("Titel_{i} Haus")),
                &[],
            )
            .unwrap(),
        );
    }
    assert_eq!(e.sync(WIFI), Some(Outcome::Done));
    let base = util::unix_now() % 1_000_000 * 100;
    for (i, u) in ups.iter().enumerate() {
        let id = s.upload(*u).unwrap().unwrap().doc.unwrap();
        let pick = |l: &[i64], n: usize| (!n.is_multiple_of(3)).then(|| l[n % 2]);
        let t: Vec<i64> = tags
            .iter()
            .copied()
            .enumerate()
            .filter(|(n, _)| (i >> n) & 1 == 1)
            .map(|x| x.1)
            .collect();
        let mut b = json!({"tags": t, "correspondent": pick(&corr, i), "document_type": pick(&types, i + 1), "storage_path": pick(&paths, i + 2),
            "created": format!("202{}-0{}-1{}", i % 4, i % 3 + 1, i), "archive_serial_number": (i % 2 == 0).then_some(base + i as i64)});
        if i % 4 == 1 {
            b["custom_fields"] = json!([{"field": field, "value": i}]);
        }
        if i == 6 {
            b["owner"] = serde_json::Value::Null;
        }
        c.patch(&format!("/api/documents/{id}/"), &b).unwrap();
    }
    let me = c.get("/api/ui_settings/", &[]).unwrap()["user"]["id"]
        .as_i64()
        .unwrap();
    let n = |v: i64| v.to_string();
    let today = util::now()[..10].to_string();
    // (rules, the same as API parameters)
    type Case = (Vec<(i64, Option<String>)>, Vec<(&'static str, String)>);
    let one = |ty: i64, v: String, p: &'static str| -> Case {
        (vec![(ty, Some(v.clone()))], vec![(p, v)])
    };
    let mut cases: Vec<Case> = vec![
        one(0, "titel_".into(), "title__icontains"),
        one(0, "%".into(), "title__icontains"),
        one(1, "100%".into(), "content__icontains"),
        one(2, n(base + 2), "archive_serial_number"),
        one(3, n(corr[0]), "correspondent__id"),
        one(4, n(types[1]), "document_type__id"),
        one(5, "true".into(), "is_in_inbox"),
        one(5, "false".into(), "is_in_inbox"),
        one(6, n(tags[1]), "tags__id__all"),
        one(7, "false".into(), "is_tagged"),
        one(8, "2021-02-15".into(), "created__date__lt"),
        one(9, "2021-02-11".into(), "created__date__gt"),
        one(10, "2022".into(), "created__year"),
        one(11, "2".into(), "created__month"),
        one(12, "14".into(), "created__day"),
        one(13, today.clone(), "added__date__lt"),
        one(14, "2020-01-01".into(), "added__date__gt"),
        one(15, today.clone(), "modified__date__lt"),
        one(16, "2020-01-01".into(), "modified__date__gt"),
        one(17, n(tags[0]), "tags__id__none"),
        one(18, "true".into(), "archive_serial_number__isnull"),
        one(18, "false".into(), "archive_serial_number__isnull"),
        one(20, "strom haus".into(), "query"),
        one(23, n(base + 2), "archive_serial_number__gt"),
        one(24, n(base + 4), "archive_serial_number__lt"),
        one(25, n(paths[0]), "storage_path__id"),
        one(32, n(me), "owner__id"),
        one(34, "true".into(), "owner__isnull"),
        one(35, n(me), "owner__id__none"),
        one(38, n(field), "custom_fields__id__all"),
        one(39, n(field), "custom_fields__id__in"),
        one(40, n(field), "custom_fields__id__none"),
        one(41, "true".into(), "has_custom_fields"),
        one(41, "false".into(), "has_custom_fields"),
        one(43, "2021-02-11".into(), "created__date__lte"),
        one(44, "2021-02-11".into(), "created__date__gte"),
        one(45, today.clone(), "added__date__lte"),
        one(46, today, "added__date__gte"),
        one(47, "text/plain".into(), "mime_type"),
        one(48, "haus".into(), "title_search"),
        one(49, "wasser".into(), "text"),
    ];
    // without a value: "has none"; several values of one kind; several conditions
    for (ty, p) in [
        (3, "correspondent__isnull"),
        (4, "document_type__isnull"),
        (25, "storage_path__isnull"),
    ] {
        cases.push((vec![(ty, None)], vec![(p, "true".into())]));
    }
    for (ty, p, l) in [
        (22, "tags__id__in", &tags[1..]),
        (26, "correspondent__id__in", &corr[..]),
        (27, "correspondent__id__none", &corr[..1]),
        (28, "document_type__id__in", &types[..]),
        (29, "document_type__id__none", &types[..1]),
        (30, "storage_path__id__in", &paths[..]),
        (31, "storage_path__id__none", &paths[..1]),
    ] {
        let joined = l.iter().map(|i| n(*i)).collect::<Vec<_>>().join(",");
        cases.push((
            l.iter().map(|i| (ty, Some(n(*i)))).collect(),
            vec![(p, joined)],
        ));
    }
    cases.push((
        vec![
            (6, Some(n(tags[0]))),
            (6, Some(n(tags[1]))),
            (17, Some(n(tags[2]))),
        ],
        vec![
            ("tags__id__all", format!("{},{}", tags[0], tags[1])),
            ("tags__id__none", n(tags[2])),
        ],
    ));

    // conditions on custom fields, which the phone applies itself, and others that only the server can
    let field = c
        .post(
            "/api/custom_fields/",
            &json!({"name": format!("Sum {}", util::unique()), "data_type": "integer"}),
        )
        .unwrap()["id"]
        .as_i64()
        .unwrap();
    let some = c
        .get("/api/documents/", &[("page_size", "3".into())])
        .unwrap();
    let some: Vec<i64> = some["results"]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["id"].as_i64().unwrap())
        .collect();
    for (id, v) in some.iter().zip([json!(3), json!(12), json!(null)]) {
        c.patch(
            &format!("/api/documents/{id}/"),
            &json!({"custom_fields": [{"field": field, "value": v}]}),
        )
        .unwrap();
    }
    for q in [
        format!("[{field},\"gte\",10]"),
        format!("[{field},\"lt\",10]"),
        format!("[{field},\"exact\",3]"),
        format!("[{field},\"exists\",true]"),
        format!("[{field},\"exists\",false]"),
        format!("[\"OR\",[[{field},\"exact\",3],[{field},\"gt\",11]]]"),
        format!("[\"NOT\",[{field},\"exact\",3]]"),
    ] {
        cases.push((vec![(42, Some(q.clone()))], vec![("custom_field_query", q)]));
    }
    for (rule, param, v) in [
        (36, "custom_fields__icontains", "12".to_string()),
        (20, "query", "title:a* OR title:b*".to_string()),
        (21, "more_like_id", some[0].to_string()),
    ] {
        cases.push((vec![(rule, Some(v.clone()))], vec![(param, v)]));
    }

    let mut views = vec![];
    for (k, (rules, _)) in cases.iter().enumerate() {
        let r: Vec<_> = rules
            .iter()
            .map(|(t, v)| json!({"rule_type": t, "value": v}))
            .collect();
        let (sort, down) = [
            ("created", true),
            ("title", false),
            ("added", true),
            ("archive_serial_number", false),
        ][k % 4];
        views.push(
            c.post("/api/saved_views/", &json!({"name": format!("V{k}"), "show_on_dashboard": false, "show_in_sidebar": false, "sort_field": sort, "sort_reverse": down, "filter_rules": r}))
                .unwrap()["id"].as_i64().unwrap(),
        );
    }
    assert_eq!(e.sync(WIFI), Some(Outcome::Done));
    let mut wrong = vec![];
    let mut empty = 0;
    for (k, (rules, params)) in cases.iter().enumerate() {
        let (sort, down) = [
            ("created", true),
            ("title", false),
            ("added", true),
            ("archive_serial_number", false),
        ][k % 4];
        let mut q = params.clone();
        q.extend([
            ("fields", "id".into()),
            ("page_size", "1000".into()),
            ("ordering", format!("{}{sort}", if down { "-" } else { "" })),
        ]);
        let server: Vec<i64> = c.get("/api/documents/", &q).unwrap()["results"]
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["id"].as_i64().unwrap())
            .collect();
        let f = Filter {
            view: Some(views[k]),
            ..Default::default()
        };
        let mut phone: Vec<i64> = s.list(&f, 1000, 0).unwrap().iter().map(|d| d.id).collect();
        let mut server_ids = server.clone();
        // documents without a number, or added in the same second, have no order of their own
        if matches!(sort, "archive_serial_number") {
            phone.sort();
            server_ids.sort();
        }
        empty += server.is_empty() as usize;
        if phone != server_ids {
            wrong.push(format!("{rules:?}: phone {phone:?}, server {server_ids:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
    assert!(empty < 8, "{empty} cases select nothing and prove little");
    let usable = |id: i64| {
        s.views()
            .unwrap()
            .iter()
            .find(|v| v.id == id)
            .unwrap()
            .usable
    };
    // there is none that only the web page could show
    assert!(views.iter().all(|v| usable(*v)));
    std::fs::remove_dir_all(&dir).unwrap();
}
