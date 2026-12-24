//! The account on the server: who it belongs to, how it is protected, and where it is signed in. And what the
//! user likes about this app.
use super::manage::{SHARE_DAYS, swatches};
use super::panel::*;
use super::*;
use crate::Cell;
use whitepaper_mobile_core::api::Client;

/// The accent colours of the web page, in its order; the app has them in `Theme` (ui/widgets.slint).
const HUES: [(&str, &str); 9] = [
    ("Teal", "#0b5f5b"),
    ("Green", "#2c6e31"),
    ("Blue", "#1d5fb4"),
    ("Indigo", "#4a4fc4"),
    ("Purple", "#7a3fb0"),
    ("Pink", "#ad2f5d"),
    ("Brick", "#9c401d"),
    ("Gold", "#755900"),
    ("Grey", "#4a463f"),
];
const PARTS: [&str; 4] = [
    "Deadlines",
    "Saved views",
    "Document types",
    "Recently added",
];
/// Facts a row of the document list can show besides: the setting and its name.
pub(super) const FACTS: [(&str, &str); 5] = [
    ("row-storage", "Storage path"),
    ("row-asn", "Serial number"),
    ("row-pages", "Pages"),
    ("row-added", "Added"),
    ("row-modified", "Changed"),
];

fn browser(agent: &str) -> String {
    let name = [
        ("Firefox", "Firefox"),
        ("Edg/", "Edge"),
        ("Chrome", "Chrome"),
        ("Safari", "Safari"),
    ]
    .iter()
    .find(|(k, _)| agent.contains(k))
    .map(|(_, n)| n.to_string());
    let mobile = ["Mobile", "Android", "iPhone"]
        .iter()
        .any(|m| agent.contains(m));
    let name = name.unwrap_or_else(|| match agent {
        "" => "Unknown browser".into(),
        a => a.chars().take(40).collect(),
    });
    format!("{name}{}", if mobile { " (mobile)" } else { "" })
}

impl Ctl {
    pub(super) fn open_account(self: &Rc<Self>) {
        self.open_board(
            Board::new("Account")
                .load(|c| c.get("/api/profile/", &[]))
                .form(|v| json!({"first_name": s(v, "first_name"), "last_name": s(v, "last_name"), "email": s(v, "email")}))
                .save("Save profile")
                .view(|c, o| {
                    let i = c.icons();
                    let two = o.data.borrow()["is_mfa_enabled"] == true;
                    vec![
                        block("Profile", vec![field(o, "first_name", "First name", ""), field(o, "last_name", "Last name", ""), exact(o, "email", "Email", "")]),
                        block("", vec![
                            c.nav("password", i.get_lock(), "Password", "Change it"),
                            c.nav("totp", i.get_phone(), "Two-factor authentication", if two { "On" } else { "Off" }),
                            c.nav("sessions", i.get_view(), "Browsers", "Where the web page is signed in"),
                            c.nav("phones", i.get_phone(), "Phones", "Which ones may connect, and the server's key"),
                            c.nav("token", i.get_edit(), "API token", "For scripts and other apps"),
                        ]),
                    ]
                })
                .act(|c, o, k, _| match k {
                    "save" => {
                        let b = o.form.borrow().clone();
                        c.work(o, move |c| c.call("PATCH", "/api/profile/", Some(&b)), |c, _| {
                            if let Some(o) = c.board() {
                                o.settled();
                            }
                            c.toast("Saved.");
                        });
                    }
                    "password" => c.open_password(),
                    "totp" => c.open_totp(o.data.borrow()["is_mfa_enabled"] == true),
                    "sessions" => c.open_sessions(),
                    "phones" => c.open_phones(),
                    "token" => c.open_token(),
                    _ => {}
                }),
        );
    }

    fn open_password(self: &Rc<Self>) {
        self.open_board(
            Board::new("Password")
                .form(|_| json!({"now": "", "new": "", "again": ""}))
                .save("Change password")
                .view(|_, o| {
                    vec![block(
                        "",
                        vec![
                            secret(o, "now", "Current password", ""),
                            secret(o, "new", "New password", "At least 8 characters"),
                            secret(o, "again", "Repeat new password", ""),
                            note("Browsers are signed out by this; phones stay signed in."),
                        ],
                    )]
                })
                .act(|c, o, k, _| {
                    if k != "save" {
                        return;
                    }
                    let (now, new) = (o.text("now"), o.text("new"));
                    if now.is_empty() || new.is_empty() {
                        return c.complain(o, "Fill in all fields.");
                    }
                    if new != o.text("again") {
                        return c.complain(o, "The new passwords do not match.");
                    }
                    let b = json!({"password": new, "current_password": now});
                    c.work(
                        o,
                        move |c| c.call("PATCH", "/api/profile/", Some(&b)),
                        |c, _| {
                            c.close_board();
                            c.toast("The password was changed.");
                        },
                    );
                }),
        );
    }

    fn open_totp(self: &Rc<Self>, on: bool) {
        if on {
            self.open_board(
                Board::new("Two-factor authentication")
                    .form(|_| json!({"password": ""}))
                    .view(|_, o| {
                        vec![block("", vec![
                            note("Signing in needs a code from your authenticator app, or a recovery code."),
                            secret(o, "password", "Confirm with your password", ""),
                            danger("off", "Turn it off"),
                        ])]
                    })
                    .act(|c, o, k, _| {
                        if k != "off" {
                            return;
                        }
                        let b = json!({"password": o.text("password")});
                        c.work(o, move |c| c.call("DELETE", "/api/profile/totp/", Some(&b)), |c, _| {
                            c.close_board();
                            c.toast("Two-factor authentication is off.");
                        });
                    }),
            );
            return;
        }
        self.open_board(
            Board::new("Two-factor authentication")
                .load(|c| c.get("/api/profile/totp/", &[]))
                .form(|_| json!({"code": "", "codes": null}))
                .view(|_, o| {
                    let codes = rows(&o.get("codes"));
                    if !codes.is_empty() {
                        let l: Vec<&str> = codes.iter().filter_map(Value::as_str).collect();
                        return vec![block("Save these recovery codes now", vec![
                            note("Each works once if you lose your authenticator. They will not be shown again."),
                            code(&l.join("\n")),
                            button("send", "Send or copy"),
                            primary("done", "I saved them"),
                        ])];
                    }
                    let d = o.data.borrow();
                    vec![
                        block("1. Add whitepaper to your authenticator app", vec![
                            note("Aegis, 2FAS, Google Authenticator or another one. If it is on this phone, it opens by itself; otherwise enter the key there."),
                            primary("open", "Open the authenticator app"),
                            code(s(&d, "secret")),
                            button("copy", "Send or copy the key"),
                        ]),
                        block("2. Enter the code it shows", vec![number(o, "code", "6-digit code", ""), primary("on", "Turn on")]),
                    ]
                })
                .act(|c, o, k, _| {
                    let d = o.data.borrow().clone();
                    match k {
                        "open" => c.ask_phone(|p| p.open_link(s(&d, "url"))),
                        "copy" => c.send_text(s(&d, "secret")),
                        "on" => {
                            let b = json!({"secret": s(&d, "secret"), "code": o.text("code").trim()});
                            let o2 = o.clone();
                            c.work(o, move |c| c.call("POST", "/api/profile/totp/", Some(&b)), move |c, v| {
                                if v["success"] != true {
                                    return c.complain(&o2, "That code is not valid. Check the time on the phone and try again.");
                                }
                                o2.put("codes", v["recovery_codes"].clone());
                                c.draw_board();
                            });
                        }
                        "send" => {
                            let l: Vec<String> = rows(&o.get("codes")).iter().filter_map(|c| c.as_str().map(str::to_string)).collect();
                            c.send_text(&l.join("\n"));
                        }
                        "done" => c.close_board(),
                        _ => {}
                    }
                }),
        );
    }

    fn open_sessions(self: &Rc<Self>) {
        self.open_board(
            Board::new("Browsers")
                .load(|c| c.get("/api/profile/sessions/", &[]))
                .view(|c, o| {
                    let all = rows(&o.data.borrow());
                    if all.is_empty() {
                        return vec![block(
                            "",
                            vec![note("The web page is not signed in anywhere.")],
                        )];
                    }
                    let l = (all.iter())
                        .map(|x| {
                            let mut hint = vec![
                                s(x, "ip").to_string(),
                                format!("last active {}", util::nice_time(s(x, "last_used"))),
                            ];
                            hint.retain(|h| !h.is_empty());
                            Cell {
                                second: "Sign out".into(),
                                ..with_value(
                                    c.nav(
                                        "one",
                                        c.icons().get_view(),
                                        &browser(s(x, "user_agent")),
                                        &hint.join(" · "),
                                    ),
                                    s(x, "id"),
                                )
                            }
                        })
                        .collect();
                    vec![
                        block("", l),
                        block("", vec![danger("all", "Sign out all browsers")]),
                    ]
                })
                .act(|c, o, k, v| {
                    let path = match k {
                        "one-second" => format!("/api/profile/sessions/{v}/"),
                        "all" => "/api/profile/sessions/".to_string(),
                        _ => return,
                    };
                    c.work(
                        o,
                        move |c| c.call("DELETE", &path, None),
                        |c, _| c.reload_board(),
                    );
                }),
        );
    }

    fn open_phones(self: &Rc<Self>) {
        self.open_board(
            Board::new("Phones")
                .load(|c| c.get("/api/profile/phones/", &[]))
                .view(|c, o| {
                    let d = o.data.borrow();
                    let how = match s(&d, "address") {
                        "" => "There is nothing to set up: sign in with the app at the server's address.".to_string(),
                        a => format!("Phones connect through {}. To pair one, sign in with the app at home or over the VPN, then approve it in a terminal on the server.", a.rsplit("://").next().unwrap_or(a)),
                    };
                    let mut out = vec![block("", vec![
                        note(&format!("The app and the server know each other's keys, and only they can read what goes between them. {how}")),
                        fact("This server's key", s(&d, "code")),
                    ])];
                    let l: Vec<Cell> = (rows(&d["phones"]).iter())
                        .map(|p| {
                            let hint = if p["approved"] == true {
                                format!("Paired {}, last active {}", util::nice_time(s(p, "created")), util::nice_time(s(p, "last_used")))
                            } else {
                                "Waits: run “whitepaper phone approve” with its code on the server".into()
                            };
                            Cell { second: format!("Remove {}", s(p, "name")).into(), ..with_value(c.nav("phone", c.icons().get_phone(), s(p, "name"), &hint), s(p, "id")) }
                        })
                        .collect();
                    out.push(block("", if l.is_empty() { vec![note("No phone yet.")] } else { l }));
                    out
                })
                .act(|c, o, k, v| {
                    if k != "phone-second" {
                        return;
                    }
                    let (o, id) = (o.clone(), v.to_string());
                    c.ask("Remove this phone?", "It is shut out at once and has to sign in again. That may be the phone in your hand.", "Remove", true, move |c| {
                        c.work(&o, move |c| c.call("DELETE", &format!("/api/profile/phones/{id}/"), None), |c, _| c.reload_board())
                    });
                }),
        );
    }

    fn open_token(self: &Rc<Self>) {
        self.open_board(
            Board::new("API token")
                .form(|_| json!({"token": ""}))
                .view(|_, o| {
                    let t = o.text("token");
                    let mut l = vec![
                        note("For scripts and other apps (“Authorization: Token …”). A new one makes all others invalid; other phones and scripts have to sign in again. This phone stays signed in."),
                        button("new", "Generate new token"),
                    ];
                    if !t.is_empty() {
                        l.push(code(&t));
                        l.push(button("send", "Send or copy"));
                    }
                    vec![block("", l)]
                })
                .act(|c, o, k, _| match k {
                    "new" => {
                        let o = o.clone();
                        c.ask("Make a new token?", "The ones there are stop working, in other apps and on other phones, too.", "Generate", true, move |c| {
                            let (e, o2) = (c.engine.clone(), o.clone());
                            c.work(&o, move |c: &Client| {
                                let v = c.call("POST", "/api/profile/generate_auth_token/", None)?;
                                let s = e.store()?;
                                // a phone with a key of its own keeps its token; one without had one of those that ended
                                if s.get("door_key").is_none() && let Some(t) = v.as_str() {
                                    s.set("token", t)?;
                                }
                                Ok(v)
                            }, move |c, v| {
                                o2.put("token", v.as_str().unwrap_or(""));
                                c.draw_board();
                            });
                        });
                    }
                    "send" => c.send_text(&o.text("token")),
                    _ => {}
                }),
        );
    }

    // ---- taste ----

    fn setting_of(&self, key: &str) -> String {
        (self.engine.store().ok())
            .and_then(|s| s.get(key))
            .unwrap_or_default()
    }

    /// The first page: nothing, "documents", "labels", "inbox" or "view:3".
    fn start_pages(&self) -> Vec<(String, String)> {
        let mut l: Vec<(String, String)> = [
            ("", "Home"),
            ("documents", "Documents"),
            ("labels", "Labels"),
            ("inbox", "Inbox"),
        ]
        .map(|(k, n)| (k.to_string(), n.to_string()))
        .to_vec();
        for v in (self.engine.store())
            .and_then(|s| s.views())
            .unwrap_or_default()
        {
            l.push((format!("view:{}", v.id), format!("View: {}", v.name)));
        }
        l
    }

    pub(super) fn open_taste(self: &Rc<Self>) {
        self.open_board(
            Board::new("Colour, dates and habits")
                .view(|c, _| {
                    let i = |k: &str| c.setting_of(k).parse::<usize>().unwrap_or(0);
                    let names: Vec<&str> = HUES.iter().map(|h| h.0).collect();
                    let tones: Vec<&str> = HUES.iter().map(|h| h.1).collect();
                    let start = c.setting_of("start");
                    let pages = c.start_pages();
                    let start = pages.iter().find(|p| p.0 == start).unwrap_or(&pages[0]);
                    let (days, version) = c.share_habits();
                    vec![
                        block(
                            "Accent colour",
                            vec![swatches("accent", &tones, &names, i("accent") as i32)],
                        ),
                        block(
                            "Date and time",
                            vec![
                                c.choose(
                                    "date_format",
                                    "Dates",
                                    util::DATES[i("date_format").min(5)],
                                    false,
                                ),
                                segments(
                                    "time_format",
                                    "",
                                    &["17:05", "5:05 pm"],
                                    i("time_format").min(1),
                                ),
                            ],
                        ),
                        block(
                            "First page",
                            vec![c.choose("start", "After opening the app", &start.1, false)],
                        ),
                        block(
                            "Share links",
                            vec![
                                c.choose(
                                    "share_days",
                                    "Valid for",
                                    SHARE_DAYS[days as usize].1,
                                    false,
                                ),
                                segments(
                                    "share_version",
                                    "",
                                    &["Searchable PDF", "Original"],
                                    version as usize,
                                ),
                            ],
                        ),
                        block(
                            "Deleting",
                            vec![switch(
                                "ask_trash",
                                "Ask before a document goes to the trash",
                                "It can be brought back either way",
                                c.setting_of("ask_trash") != "0",
                            )],
                        ),
                    ]
                })
                .act(|c, _, k, v| {
                    let pick = |c: &Rc<Ctl>,
                                title: &str,
                                key: &'static str,
                                names: Vec<&str>,
                                now: usize| {
                        c.choose_word(title, &names, now, move |c, i| c.habit(key, &i.to_string()));
                    };
                    let i = |k: &str| c.setting_of(k).parse::<usize>().unwrap_or(0);
                    match k {
                        "date_format" => {
                            pick(c, "Dates", "date_format", util::DATES.to_vec(), i(k))
                        }
                        "share_days" => pick(
                            c,
                            "Valid for",
                            "share_days",
                            SHARE_DAYS.iter().map(|d| d.1).collect(),
                            c.share_habits().0 as usize,
                        ),
                        "start" => {
                            let pages = c.start_pages();
                            let now = c.setting_of("start");
                            let at = pages.iter().position(|p| p.0 == now).unwrap_or(0);
                            let names: Vec<&str> = pages.iter().map(|p| p.1.as_str()).collect();
                            let keys: Vec<String> = pages.iter().map(|p| p.0.clone()).collect();
                            c.choose_word("First page", &names, at, move |c, i| {
                                c.habit("start", &keys[i])
                            });
                        }
                        k => {
                            if let Some(k) = k.strip_prefix("set:") {
                                let v = if k == "ask_trash" && v.is_empty() {
                                    "0"
                                } else {
                                    v
                                };
                                c.habit(k, v);
                            }
                        }
                    }
                }),
        );
    }
    fn habit(self: &Rc<Self>, k: &str, v: &str) {
        self.setting(k, v);
        self.refresh();
        self.draw_board();
    }

    /// What else the rows of the document list show.
    pub(super) fn open_facts(self: &Rc<Self>) {
        self.open_board(
            Board::new("More facts in lists")
                .view(|c, _| {
                    let l = (FACTS.iter())
                        .map(|(k, n)| switch(k, n, "", c.setting_of(k) == "1"))
                        .collect();
                    let on: Vec<i64> = c
                        .engine
                        .store()
                        .map(|s| s.json("row-fields"))
                        .unwrap_or_default();
                    let mut f: Vec<Cell> = (c.engine.store())
                        .and_then(|s| s.raw_entities("custom_fields"))
                        .unwrap_or_default()
                        .iter()
                        .map(|(id, f)| {
                            switch(&format!("field{id}"), s(f, "name"), "", on.contains(id))
                        })
                        .collect();
                    if f.is_empty() {
                        f.push(note("There are no custom fields."));
                    }
                    vec![block("", l), block("Custom fields", f)]
                })
                .act(|c, _, k, v| {
                    let Some(k) = k.strip_prefix("set:") else {
                        return;
                    };
                    let Some(id) = k.strip_prefix("field").and_then(|i| i.parse::<i64>().ok())
                    else {
                        return c.habit(k, if v == "1" { "1" } else { "0" });
                    };
                    let mut l: Vec<i64> = c
                        .engine
                        .store()
                        .map(|s| s.json("row-fields"))
                        .unwrap_or_default();
                    l.retain(|x| *x != id);
                    if v == "1" {
                        l.push(id);
                    }
                    c.habit("row-fields", &json!(l).to_string());
                }),
        );
    }

    /// The parts of the start page in the order chosen.
    pub(super) fn home_order(&self) -> Vec<i32> {
        let mut l: Vec<i32> = self
            .engine
            .store()
            .map(|s| s.json("home-order"))
            .unwrap_or_default();
        l.retain(|p| (0..4).contains(p));
        l.dedup();
        for p in 0..4 {
            if !l.contains(&p) {
                l.push(p);
            }
        }
        l
    }

    pub(super) fn open_home(self: &Rc<Self>) {
        self.open_board(
            Board::new("Order and length")
                .view(|c, _| {
                    let mut l = vec![note("Tap a part to move it up.")];
                    for (at, p) in c.home_order().iter().enumerate() {
                        l.push(with_value(
                            c.nav(
                                "up",
                                c.icons().get_up(),
                                &format!("{}. {}", at + 1, PARTS[*p as usize]),
                                "",
                            ),
                            &at.to_string(),
                        ));
                    }
                    let n = c.home_length();
                    let missed = c.missed_days();
                    vec![
                        block("Order", l),
                        block(
                            "Length",
                            vec![
                                segments(
                                    "home-length",
                                    "Entries in each part",
                                    &["3", "5", "8", "12", "20"],
                                    LENGTHS.iter().position(|l| *l == n).unwrap_or(1),
                                ),
                                segments(
                                    "deadline-missed",
                                    "Show missed deadlines for",
                                    &["Never", "2 weeks", "Month", "Year"],
                                    MISSED.iter().position(|l| *l == missed).unwrap_or(1),
                                ),
                            ],
                        ),
                    ]
                })
                .act(|c, _, k, v| match k {
                    "up" => {
                        let at: usize = v.parse().unwrap_or(0);
                        let mut l = c.home_order();
                        if at > 0 && at < l.len() {
                            l.swap(at - 1, at);
                            c.habit("home-order", &json!(l).to_string());
                        }
                    }
                    "set:home-length" => c.habit(
                        "home-length",
                        &LENGTHS[v.parse::<usize>().unwrap_or(1).min(4)].to_string(),
                    ),
                    "set:deadline-missed" => c.habit(
                        "deadline-missed",
                        &MISSED[v.parse::<usize>().unwrap_or(1).min(3)].to_string(),
                    ),
                    _ => {}
                }),
        );
    }
    pub(super) fn home_length(&self) -> usize {
        self.setting_of("home-length").parse().unwrap_or(LENGTHS[1])
    }
    fn missed_days(&self) -> i32 {
        self.setting_of("deadline-missed")
            .parse()
            .unwrap_or(MISSED[1])
    }

    /// Where the app begins, if the user wants another page than the first.
    pub(super) fn start_page(self: &Rc<Self>) {
        match self.setting_of("start").as_str() {
            "documents" => self.go(Page::Documents),
            "labels" => self.go(Page::Labels),
            "inbox" => self.go(Page::Inbox),
            v => {
                if let Some(id) = v.strip_prefix("view:").and_then(|i| i.parse().ok()) {
                    self.choose_view(id);
                }
            }
        }
    }
}

const LENGTHS: [usize; 5] = [3, 5, 8, 12, 20];
const MISSED: [i32; 4] = [0, 14, 30, 365];
