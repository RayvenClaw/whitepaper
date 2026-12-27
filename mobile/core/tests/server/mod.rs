//! A small stand-in for the whitepaper server that can fail in every way a connection can.
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, HashMap},
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::{Arc, Mutex, MutexGuard},
};

#[derive(Default)]
pub struct State {
    pub docs: BTreeMap<i64, Value>,
    pub files: HashMap<i64, Vec<u8>>,
    /// Task id → (file name, state, document or message).
    pub tasks: Vec<(String, String, String, Value)>,
    pub log: Vec<String>,
    /// Close every connection without an answer.
    pub down: bool,
    /// Take the next upload in, but close the connection instead of answering.
    pub lose_upload_answer: bool,
    /// Close the connection after so many bytes of the next file.
    pub cut_file_at: Option<usize>,
    /// Damage the next file on its way.
    pub damage: bool,
    /// Refuse the token.
    pub signed_out: bool,
    /// Answer the next upload with this.
    pub refuse_upload: Option<(u16, Value)>,
    /// Uploads stay "being processed".
    pub slow_tasks: bool,
    /// Leave this document out of the listing, as paging over a changing list can.
    pub skip_in_list: Option<i64>,
    pub refuse_patch: bool,
    /// Custom fields.
    pub fields: Vec<Value>,
    pub trash: Vec<Value>,
    pub views: Vec<Value>,
    /// Tags made by a client.
    pub tags: Vec<Value>,
    /// Answer 500 to requests containing one of these.
    pub broken: Vec<String>,
    /// Seconds to wait in the middle of the next file.
    pub slow_file: Option<u64>,
    /// What becomes of a request for mutual TLS; 0: the server does not know it.
    pub upgrade: u16,
    /// The thumbnail of every document, as PNG.
    pub thumb: Option<Vec<u8>>,
    /// Answers for "GET /api/status/" and the like, before anything else is looked for.
    pub answers: HashMap<String, Value>,
    /// What was sent, as "POST /api/tags/" with its query, and the body.
    pub sent: Vec<(String, Value)>,
}

#[derive(Clone)]
pub struct Server {
    pub url: String,
    state: Arc<Mutex<State>>,
}

pub fn sha(b: &[u8]) -> String {
    data_encoding::HEXLOWER.encode(&Sha256::digest(b))
}

pub fn doc(id: i64, title: &str, file: &[u8]) -> Value {
    json!({"id": id, "title": title, "content": format!("content of {title}"), "created": "2024-03-15", "added": format!("2024-03-16T10:00:{:02}Z", id % 60),
        "modified": "2024-03-16T10:00:00Z", "correspondent": null, "document_type": null, "storage_path": null, "tags": [], "notes": [], "custom_fields": [],
        "original_file_name": format!("{id}.pdf"), "archived_file_name": null, "mime_type": "application/pdf", "page_count": 1, "user_can_change": true,
        "archive_serial_number": null, "owner": 1, "versions": [{"id": id, "checksum": sha(file)}]})
}

impl Server {
    pub fn start() -> Server {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let s = Server {
            url: format!("http://{}", l.local_addr().unwrap()),
            state: Default::default(),
        };
        let s2 = s.clone();
        std::thread::spawn(move || {
            for c in l.incoming().flatten() {
                let s = s2.clone();
                std::thread::spawn(move || {
                    let _ = s.serve(c);
                });
            }
        });
        s
    }

    pub fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap()
    }

    pub fn add(&self, id: i64, title: &str) {
        let file = format!("%PDF file {id} {}", "x".repeat(200_000)).into_bytes();
        let mut s = self.state();
        s.docs.insert(id, doc(id, title, &file));
        s.files.insert(id, file);
    }

    /// The body of the last request to this address.
    #[allow(dead_code)]
    pub fn last(&self, what: &str) -> Option<Value> {
        let st = self.state();
        let l = st.sent.iter().rev().find(|(w, _)| w == what);
        l.map(|(_, b)| b.clone())
    }

    pub fn hits(&self, what: &str) -> usize {
        self.state().log.iter().filter(|l| l.contains(what)).count()
    }

    fn serve(&self, c: TcpStream) -> std::io::Result<()> {
        let mut r = BufReader::new(c.try_clone()?);
        let mut line = String::new();
        r.read_line(&mut line)?;
        let mut it = line.split_whitespace();
        let (method, target) = (
            it.next().unwrap_or("").to_string(),
            it.next().unwrap_or("").to_string(),
        );
        let mut h: HashMap<String, String> = HashMap::new();
        loop {
            let mut l = String::new();
            r.read_line(&mut l)?;
            let Some((k, v)) = l.trim().split_once(':') else {
                break;
            };
            h.insert(k.to_lowercase(), v.trim().to_string());
        }
        let len = h
            .get("content-length")
            .and_then(|v| v.parse().ok())
            .unwrap_or(0);
        let mut body = vec![0u8; len];
        r.read_exact(&mut body)?;
        let mut st = self.state();
        if st.down {
            return Ok(());
        }
        st.log.push(format!("{method} {target}"));
        if st
            .broken
            .iter()
            .any(|b| format!("{method} {target}").contains(b.as_str()))
        {
            return answer(c, 500, &json!({"detail": "Internal error"}));
        }
        let (path, query) = target.split_once('?').unwrap_or((&target, ""));
        let q: HashMap<String, String> = query
            .split('&')
            .filter_map(|p| p.split_once('='))
            .map(|(k, v)| (k.to_string(), v.replace("%2C", ",")))
            .collect();
        if path == "/api/mtls/" && st.upgrade > 0 {
            return answer(c, st.upgrade, &json!({"detail": "Not like this."}));
        }
        if path == "/api/token/" {
            let b: Value = serde_json::from_slice(&body).unwrap();
            return match (b["password"].as_str(), b["code"].as_str()) {
                (Some("right"), Some("123456")) => {
                    st.signed_out = false;
                    answer(c, 200, &json!({"token": "tok"}))
                }
                (Some("right"), None) => answer(
                    c,
                    400,
                    &json!({"non_field_errors": ["MFA code is required"]}),
                ),
                (Some("right"), _) => {
                    answer(c, 400, &json!({"non_field_errors": ["Invalid MFA code"]}))
                }
                _ => answer(
                    c,
                    400,
                    &json!({"non_field_errors": ["Unable to log in with provided credentials."]}),
                ),
            };
        }
        if h.get("authorization").map(String::as_str) != Some("Token tok") || st.signed_out {
            return answer(
                c,
                401,
                &json!({"detail": "Authentication credentials were not provided."}),
            );
        }
        if method != "GET" {
            let b = serde_json::from_slice(&body).unwrap_or(json!(body.len()));
            st.sent.push((format!("{method} {target}"), b));
        }
        if path.ends_with("/image/")
            && let Some(p) = st.thumb.clone()
        {
            let mut b = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                p.len()
            )
            .into_bytes();
            b.extend(p);
            return c.shutdown_after(&b);
        }
        if let Some(v) = st.answers.get(&format!("{method} {path}")).cloned() {
            return answer(c, 200, &v);
        }
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        match (method.as_str(), parts.as_slice()) {
            ("GET", ["api", "tags"]) => {
                let mut l = vec![
                    json!({"id": 1, "name": "Inbox", "is_inbox_tag": true}),
                    json!({"id": 2, "name": "Tax"}),
                ];
                l.extend(st.tags.clone());
                answer(c, 200, &page(l))
            }
            ("POST", ["api", "tags"]) => {
                let mut b: Value = serde_json::from_slice(&body).unwrap();
                if b["name"] == "Tax" {
                    return answer(
                        c,
                        400,
                        &json!({"name": ["Object violates owner / name unique constraint"]}),
                    );
                }
                b["id"] = json!(50 + st.tags.len());
                st.tags.push(b.clone());
                answer(c, 201, &b)
            }
            ("GET", ["api", "correspondents"]) => answer(
                c,
                200,
                &page(vec![json!({"id": 1, "name": "City Utilities"})]),
            ),
            ("GET", ["api", "document_types"]) => {
                answer(c, 200, &page(vec![json!({"id": 1, "name": "Invoice"})]))
            }
            ("GET", ["api", "storage_paths"]) => answer(c, 200, &page(vec![])),
            ("GET", ["api", "custom_fields"]) => {
                let f = st.fields.clone();
                answer(c, 200, &page(f))
            }
            ("GET", ["api", "trash"]) => {
                let t = st.trash.clone();
                answer(c, 200, &page(t))
            }
            ("POST", ["api", "trash"]) => {
                let b: Value = serde_json::from_slice(&body).unwrap();
                let ids = b["documents"].as_array().unwrap().clone();
                // like the real one: nothing at all if one of them is not there, and everything for an empty list
                assert!(!ids.is_empty(), "this would empty the whole trash");
                if !ids.iter().all(|i| st.trash.iter().any(|d| d["id"] == *i)) {
                    let m = "Some documents in the list have not yet been deleted.";
                    return answer(c, 400, &json!({"documents": [m]}));
                }
                let (back, stay) = std::mem::take(&mut st.trash)
                    .into_iter()
                    .partition(|d| ids.contains(&d["id"]));
                st.trash = stay;
                for d in back {
                    // those a test has put there itself are only a name
                    if b["action"] == "restore" && d.get("versions").is_some() {
                        st.docs.insert(d["id"].as_i64().unwrap(), d);
                    }
                }
                answer(c, 200, &json!({"result": "OK", "doc_ids": ids}))
            }
            ("GET", ["api", "saved_views"]) => {
                let v = st.views.clone();
                answer(c, 200, &page(v))
            }
            ("GET", ["api", "documents"]) => {
                let ids: Option<Vec<i64>> = q
                    .get("id__in")
                    .map(|v| v.split(',').filter_map(|x| x.parse().ok()).collect());
                let skip = st.skip_in_list.filter(|_| ids.is_none());
                let mut l: Vec<Value> = st
                    .docs
                    .values()
                    .filter(|d| {
                        ids.as_ref()
                            .is_none_or(|i| i.contains(&d["id"].as_i64().unwrap()))
                    })
                    .filter(|d| {
                        q.get("checksum__iexact")
                            .is_none_or(|s| d["versions"][0]["checksum"] == **s)
                    })
                    .filter(|d| d["id"].as_i64() != skip)
                    // stands for every condition only the server can apply
                    .filter(|d| {
                        !q.contains_key("custom_fields__icontains") || d["id"].as_i64() <= Some(2)
                    })
                    .cloned()
                    .collect();
                if let Some(f) = q.get("fields") {
                    let keep: Vec<&str> = f.split(',').collect();
                    for d in &mut l {
                        d.as_object_mut()
                            .unwrap()
                            .retain(|k, _| keep.contains(&k.as_str()));
                    }
                }
                answer(c, 200, &page(l))
            }
            ("POST", ["api", "documents", "post_document"]) => {
                if let Some((code, b)) = st.refuse_upload.take() {
                    return answer(c, code, &b);
                }
                let text = String::from_utf8_lossy(&body).to_string();
                let name = text
                    .split("filename=\"")
                    .nth(1)
                    .unwrap()
                    .split('"')
                    .next()
                    .unwrap()
                    .to_string();
                let title = text
                    .split("name=\"title\"")
                    .nth(1)
                    .map(|t| t.trim_start().lines().next().unwrap().to_string())
                    .unwrap_or_else(|| name.clone());
                let at = body.windows(4).position(|w| w == b"%PDF").unwrap();
                let end = body[at..].windows(4).position(|w| w == b"\r\n--").unwrap() + at;
                let file = body[at..end].to_vec();
                let id = st.docs.keys().max().unwrap_or(&0) + 1;
                let task = format!("task-{}", st.tasks.len());
                if st.slow_tasks {
                    st.tasks
                        .push((task.clone(), name, "STARTED".into(), Value::Null));
                } else {
                    st.docs.insert(id, doc(id, &title, &file));
                    st.files.insert(id, file);
                    st.tasks
                        .push((task.clone(), name, "SUCCESS".into(), json!(id)));
                }
                if std::mem::take(&mut st.lose_upload_answer) {
                    return Ok(());
                }
                answer(c, 200, &json!(task))
            }
            ("GET", ["api", "tasks"]) => {
                let l: Vec<Value> = st
                    .tasks
                    .iter()
                    .filter(|t| q.get("task_id").is_none_or(|i| *i == t.0))
                    .map(|(id, name, s, d)| {
                        let failed = s == "FAILURE";
                        json!({"task_id": id, "task_file_name": name, "status": s, "date_created": whitepaper_mobile_core::util::now(),
                            "related_document": if failed { Value::Null } else { d.clone() }, "result": if failed { d.clone() } else { Value::Null }, "duplicate_documents": []})
                    })
                    .collect();
                answer(c, 200, &json!(l))
            }
            ("POST", ["api", "documents", "bulk_edit"]) => {
                let b: Value = serde_json::from_slice(&body).unwrap();
                if b["method"] != "modify_tags" {
                    return answer(
                        c,
                        200,
                        &json!({"result": "OK", "affected_documents": b["documents"]}),
                    );
                }
                let id = b["documents"][0].as_i64().unwrap();
                let list = |v: &Value| v.as_array().unwrap().clone();
                let d = st.docs.get_mut(&id).unwrap();
                let mut t = list(&d["tags"]);
                t.retain(|x| !list(&b["parameters"]["remove_tags"]).contains(x));
                t.extend(list(&b["parameters"]["add_tags"]));
                d["tags"] = json!(t);
                answer(c, 200, &json!({"result": "OK"}))
            }
            (m, ["api", "documents", id, rest @ ..]) => {
                let id: i64 = id.parse().unwrap();
                let Some(d) = st.docs.get(&id).cloned() else {
                    return answer(c, 404, &json!({"detail": "Not found."}));
                };
                match (m, rest) {
                    ("GET", []) => answer(c, 200, &d),
                    ("DELETE", []) => {
                        let d = st.docs.remove(&id);
                        st.trash.extend(d);
                        c.shutdown_after(b"HTTP/1.1 204 No Content\r\nConnection: close\r\n\r\n")
                    }
                    ("PATCH", []) => {
                        if st.refuse_patch {
                            return answer(
                                c,
                                403,
                                &json!({"detail": "You do not have permission to perform this action."}),
                            );
                        }
                        let b: Value = serde_json::from_slice(&body).unwrap();
                        let d = st.docs.get_mut(&id).unwrap();
                        d.as_object_mut()
                            .unwrap()
                            .extend(b.as_object().unwrap().clone());
                        d["modified"] = json!("2025-01-01T00:00:00Z");
                        let d = d.clone();
                        answer(c, 200, &d)
                    }
                    ("GET", ["notes"]) => answer(c, 200, &d["notes"]),
                    ("POST", ["notes"]) => {
                        let b: Value = serde_json::from_slice(&body).unwrap();
                        let d = st.docs.get_mut(&id).unwrap();
                        d["notes"].as_array_mut().unwrap().push(json!({"note": b["note"], "created": whitepaper_mobile_core::util::now()}));
                        let n = d["notes"].clone();
                        answer(c, 200, &n)
                    }
                    ("GET", ["thumb"]) => match &st.thumb {
                        Some(t) => {
                            let mut b = format!("HTTP/1.1 200 OK\r\nETag: \"t{id}\"\r\nContent-Length: {}\r\nConnection: close\r\n\r\n", t.len()).into_bytes();
                            b.extend(t);
                            c.shutdown_after(&b)
                        }
                        None => answer(c, 404, &json!({"detail": "Not found."})),
                    },
                    ("GET", ["preview" | "download"]) => {
                        let mut f = st.files[&id].clone();
                        let tag = format!("\"{}\"", sha(&f));
                        if h.get("if-none-match") == Some(&tag) {
                            return c.shutdown_after(
                                b"HTTP/1.1 304 Not Modified\r\nConnection: close\r\n\r\n",
                            );
                        }
                        if std::mem::take(&mut st.damage) {
                            f[100] ^= 1;
                        }
                        let from = h
                            .get("range")
                            .filter(|_| h.get("if-range") == Some(&tag))
                            .and_then(|r| {
                                r.strip_prefix("bytes=")?
                                    .strip_suffix('-')?
                                    .parse::<usize>()
                                    .ok()
                            });
                        let head = match from {
                            Some(n) => {
                                st.log.push(format!("RESUMED {id}"));
                                format!(
                                    "HTTP/1.1 206 Partial Content\r\nContent-Range: bytes {n}-{}/{}\r\n",
                                    f.len() - 1,
                                    f.len()
                                )
                            }
                            None => "HTTP/1.1 200 OK\r\n".into(),
                        };
                        let part = f[from.unwrap_or(0)..].to_vec();
                        let mut out = format!(
                            "{head}ETag: {tag}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            part.len()
                        )
                        .into_bytes();
                        if let Some(n) = st.slow_file.take() {
                            drop(st);
                            std::thread::sleep(std::time::Duration::from_secs(n));
                            return c.shutdown_after(&[out, part.to_vec()].concat());
                        }
                        let cut = st.cut_file_at.take();
                        out.extend(&part[..cut.unwrap_or(part.len()).min(part.len())]);
                        c.shutdown_after(&out)
                    }
                    _ => answer(c, 405, &json!({"detail": "Method not allowed."})),
                }
            }
            _ => answer(c, 404, &json!({"detail": "Not found."})),
        }
    }
}

fn page(l: Vec<Value>) -> Value {
    json!({"count": l.len(), "next": null, "previous": null, "results": l})
}

trait Finish {
    fn shutdown_after(self, b: &[u8]) -> std::io::Result<()>;
}
impl Finish for TcpStream {
    fn shutdown_after(mut self, b: &[u8]) -> std::io::Result<()> {
        self.write_all(b)?;
        self.shutdown(std::net::Shutdown::Write)
    }
}

fn answer(c: TcpStream, code: u16, v: &Value) -> std::io::Result<()> {
    let b = v.to_string();
    c.shutdown_after(format!("HTTP/1.1 {code} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{b}", b.len()).as_bytes())
}
