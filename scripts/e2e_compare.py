#!/usr/bin/env python3
"""End-to-end comparison of whitepaper against a real paperless-ngx instance.

Runs the same scenario against both servers (fresh instances, same admin credentials) and compares
  * HTTP status codes,
  * response *shapes* (JSON key paths and value types),
  * selected values (hit counts, extracted text similarity, task outcomes ...).

usage: e2e_compare.py REF_URL OURS_URL USER PASSWORD FIXTURE_DIR
"""
import difflib, io, json, mimetypes, os, sys, time, urllib.error, urllib.parse, urllib.request, uuid, zipfile

REF, OURS, USER, PW, FX = sys.argv[1:6]


class Client:
    def __init__(self, base):
        self.base, self.token = base.rstrip("/"), None

    def req(self, method, path, body=None, accept="application/json; version=10", token="default", raw=False, files=None, fields=None, headers=None):
        url = self.base + path
        h = {"Accept": accept, **(headers or {})}
        tok = self.token if token == "default" else token
        if tok:
            h["Authorization"] = "Token " + tok
        data = None
        if files is not None:
            boundary = uuid.uuid4().hex
            buf = io.BytesIO()
            for k, v in (fields or []):
                buf.write(f"--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n".encode())
            for k, (name, content) in files.items():
                ct = mimetypes.guess_type(name)[0] or "application/octet-stream"
                buf.write(f"--{boundary}\r\nContent-Disposition: form-data; name=\"{k}\"; filename=\"{name}\"\r\nContent-Type: {ct}\r\n\r\n".encode() + content + b"\r\n")
            buf.write(f"--{boundary}--\r\n".encode())
            data, h["Content-Type"] = buf.getvalue(), f"multipart/form-data; boundary={boundary}"
        elif body is not None:
            data, h["Content-Type"] = json.dumps(body).encode(), "application/json"
        r = urllib.request.Request(url, data=data, method=method, headers=h)
        try:
            with urllib.request.urlopen(r, timeout=120) as resp:
                status, hdrs, content = resp.status, dict(resp.headers), resp.read()
        except urllib.error.HTTPError as e:
            status, hdrs, content = e.code, dict(e.headers), e.read()
        if raw:
            return status, hdrs, content
        try:
            return status, hdrs, json.loads(content) if content else None
        except ValueError:
            return status, hdrs, content[:200].decode("utf8", "replace")

    def login(self, user, pw):
        s, _, j = self.req("POST", "/api/token/", {"username": user, "password": pw}, token=None)
        assert s == 200, (self.base, s, j)
        self.token = j["token"]


def shape(x):
    if isinstance(x, dict):
        return {k: shape(v) for k, v in x.items()}
    if isinstance(x, list):
        out = None
        for e in x:
            out = merge(out, shape(e))
        return [out] if out is not None else []
    return "null" if x is None else {bool: "bool", int: "int", float: "number", str: "str"}.get(type(x), type(x).__name__)


def merge(a, b):
    if a is None:
        return b
    if isinstance(a, dict) and isinstance(b, dict):
        return {k: merge(a.get(k), b.get(k)) if (k in a and k in b) else (a.get(k, b.get(k))) for k in {*a, *b}}
    if isinstance(a, list) and isinstance(b, list):
        return [merge(a[0] if a else None, b[0] if b else None)] if (a or b) else []
    if a == b:
        return a
    return "/".join(sorted({*str(a).split("/"), *str(b).split("/")}))


def diff_shape(ref, ours, path=""):
    out = []
    if isinstance(ref, dict) and isinstance(ours, dict):
        for k in sorted({*ref, *ours}):
            if k not in ours:
                out.append((f"{path}.{k}", "MISSING in whitepaper", ref[k], None))
            elif k not in ref:
                out.append((f"{path}.{k}", "extra in whitepaper", None, ours[k]))
            else:
                out += diff_shape(ref[k], ours[k], f"{path}.{k}")
    elif isinstance(ref, list) and isinstance(ours, list):
        if ref and ours:
            out += diff_shape(ref[0], ours[0], path + "[]")
    elif ref != ours:
        rs, os_ = set(str(ref).split("/")), set(str(ours).split("/"))
        if rs != os_ and not (rs <= os_ and "null" in os_ - rs) and not (os_ <= rs and "null" in rs - os_):
            out.append((path, "type differs", ref, ours))
        elif rs != os_:
            out.append((path, "null-ability differs", ref, ours))
    return out


class Obs(dict):
    def rec(self, name, resp, value=None):
        s, h, j = resp
        self[name] = {"status": s, "shape": shape(j) if isinstance(j, (dict, list)) else type(j).__name__, "value": value, "headers": {k.lower(): v for k, v in h.items()}}
        return j


def wait_task(c, task_id, timeout=240):
    t0 = time.time()
    while time.time() - t0 < timeout:
        s, _, j = c.req("GET", f"/api/tasks/?task_id={task_id}")
        if s == 200 and j["results"] and j["results"][0]["status"] in ("success", "failure", "revoked"):
            return j["results"][0]
        time.sleep(1.5)
    return None


def sim(a, b):
    n = lambda s: " ".join((s or "").lower().split())
    return round(difflib.SequenceMatcher(None, n(a), n(b)).ratio(), 3)


def scenario(c, o):
    S = lambda name, method, path, body=None, **kw: o.rec(name, c.req(method, path, body, **kw))
    # ---------------------------------------------------------------- auth & headers
    o.rec("auth.token_bad", c.req("POST", "/api/token/", {"username": USER, "password": "wrong-password"}, token=None))
    o.rec("auth.token_missing", c.req("POST", "/api/token/", {}, token=None))
    o.rec("auth.unauthenticated", c.req("GET", "/api/documents/", token=None))
    c.login(USER, PW)
    o.rec("auth.bad_token", c.req("GET", "/api/documents/", token="deadbeef"))
    o.rec("hdr.default", c.req("GET", "/api/status/"))
    o.rec("hdr.v9", c.req("GET", "/api/status/", accept="application/json; version=9"))
    o.rec("hdr.v99", c.req("GET", "/api/status/", accept="application/json; version=99"))
    S("root", "GET", "/api/")
    # ---------------------------------------------------------------- taxonomy
    S("tag.create", "POST", "/api/tags/", {"name": "Rechnung", "color": "#ff0000", "match": "rechnung", "matching_algorithm": 1, "is_insensitive": True})
    S("tag.create_inbox", "POST", "/api/tags/", {"name": "Posteingang", "is_inbox_tag": True})
    S("tag.create_invalid", "POST", "/api/tags/", {"color": "#fff"})
    S("tag.create_dup", "POST", "/api/tags/", {"name": "rechnung"})
    S("tag.create_badalg", "POST", "/api/tags/", {"name": "x", "matching_algorithm": 99})
    S("tag.create_badregex", "POST", "/api/tags/", {"name": "y", "matching_algorithm": 4, "match": "("})
    S("tag.get", "GET", "/api/tags/1/")
    S("tag.get_404", "GET", "/api/tags/999/")
    S("tag.patch", "PATCH", "/api/tags/1/", {"color": "#00ff00"})
    S("tag.list", "GET", "/api/tags/")
    S("tag.list_full_perms", "GET", "/api/tags/?full_perms=true")
    S("tag.list_filter", "GET", "/api/tags/?name__icontains=rech&ordering=-name&page_size=1")
    S("tag.list_badpage", "GET", "/api/tags/?page=9")
    S("corr.create1", "POST", "/api/correspondents/", {"name": "Stadtwerke München", "match": "Stadtwerke", "matching_algorithm": 3})
    S("corr.create2", "POST", "/api/correspondents/", {"name": "Acme", "match": "Acme", "matching_algorithm": 3})
    S("corr.list", "GET", "/api/correspondents/")
    S("corr.get", "GET", "/api/correspondents/1/")
    S("dtype.create", "POST", "/api/document_types/", {"name": "Rechnungen", "match": "Rechnung", "matching_algorithm": 1})
    S("dtype.list", "GET", "/api/document_types/")
    S("spath.create", "POST", "/api/storage_paths/", {"name": "Nach Jahr", "path": "{{ created_year }}/{{ correspondent }}/{{ title }}"})
    S("spath.list", "GET", "/api/storage_paths/")
    cf_ids = {}
    for t, extra in [("string", None), ("url", None), ("date", None), ("boolean", None), ("integer", None), ("float", None), ("monetary", {"default_currency": "EUR"}),
                     ("documentlink", None), ("select", {"select_options": [{"label": "Offen"}, {"label": "Bezahlt"}]}), ("longtext", None)]:
        j = S(f"cf.create_{t}", "POST", "/api/custom_fields/", {"name": f"cf_{t}", "data_type": t, **({"extra_data": extra} if extra else {})})
        cf_ids[t] = j.get("id") if isinstance(j, dict) else None
    S("cf.create_invalid", "POST", "/api/custom_fields/", {"name": "bad", "data_type": "nope"})
    S("cf.list", "GET", "/api/custom_fields/")
    # ---------------------------------------------------------------- users, groups, profile
    S("group.create", "POST", "/api/groups/", {"name": "Buchhaltung", "permissions": ["view_document", "view_tag"]})
    S("group.list", "GET", "/api/groups/")
    uj = S("user.create", "POST", "/api/users/", {"username": "erika", "password": "Muster-Passwort-9", "first_name": "Erika", "last_name": "Muster", "user_permissions": ["view_document", "view_tag", "view_correspondent", "view_documenttype", "view_storagepath"], "groups": [1]})
    erika = uj["id"] if isinstance(uj, dict) else 2
    admin = c.req("GET", "/api/ui_settings/")[2]["user"]["id"]
    S("user.get", "GET", f"/api/users/{erika}/")
    S("user.list", "GET", "/api/users/")
    S("user.dup", "POST", "/api/users/", {"username": "erika", "password": "Muster-Passwort-9"})
    S("profile", "GET", "/api/profile/")
    S("ui_settings", "GET", "/api/ui_settings/")
    S("ui_settings.post", "POST", "/api/ui_settings/", {"settings": {"theme": "x"}})
    S("config", "GET", "/api/config/")
    S("remote_version", "GET", "/api/remote_version/")
    S("status", "GET", "/api/status/")
    S("statistics.empty", "GET", "/api/statistics/")
    S("next_asn.empty", "GET", "/api/documents/next_asn/")
    # ---------------------------------------------------------------- uploads (sequential => identical ids)
    uploads = [
        ("rechnung_stadtwerke.png", []), ("rechnung_stadtwerke.jpg", []), ("invoice_acme.png", []), ("mietvertrag.png", [("title", "Mietvertrag Meier"), ("tags", "1"), ("archive_serial_number", "42")]),
        ("scan_stadtwerke.pdf", []), ("scan_two_pages.pdf", []), ("quartalsbericht.pdf", []), ("bericht_text.pdf", []), ("rechnung_gedreht.png", []), ("notes.txt", []), ("readme.md", []),
    ]
    task_outcomes = {}
    for name, fields in uploads:
        content = open(os.path.join(FX, name), "rb").read()
        r = c.req("POST", "/api/documents/post_document/", files={"document": (name, content)}, fields=fields)
        o.rec(f"upload.{name}", r)
        tid = r[2] if isinstance(r[2], str) else None
        t = wait_task(c, tid) if tid else None
        task_outcomes[name] = (t or {}).get("status")
        if t:
            o.rec(f"task.{name}", (200, {}, t), value=t.get("status"))
    o.rec("task.statuses", (200, {}, {}), value=task_outcomes)
    # duplicate + garbage
    r = c.req("POST", "/api/documents/post_document/", files={"document": ("again.png", open(os.path.join(FX, "invoice_acme.png"), "rb").read())})
    t = wait_task(c, r[2]) if isinstance(r[2], str) else None
    o.rec("task.duplicate", (200, {}, t or {}), value=(t or {}).get("status"))
    r = c.req("POST", "/api/documents/post_document/", files={"document": ("junk.bin", b"\x00\x01\x02garbage")})
    t = wait_task(c, r[2]) if isinstance(r[2], str) else None
    o.rec("task.unsupported", (200, {}, t or {}), value=(t or {}).get("status"))
    o.rec("upload.nofile", c.req("POST", "/api/documents/post_document/", files={}, fields=[("title", "x")]))
    S("tasks.v10", "GET", "/api/tasks/")
    S("tasks.v9", "GET", "/api/tasks/", accept="application/json; version=9")
    S("tasks.summary", "GET", "/api/tasks/summary/")
    S("tasks.status_counts", "GET", "/api/tasks/status_counts/")
    S("tasks.active", "GET", "/api/tasks/active/")
    # ---------------------------------------------------------------- documents: shapes and values
    s, _, lst = c.req("GET", "/api/documents/?ordering=id&page_size=100")
    docs = lst["results"] if s == 200 else []
    o.rec("docs.list", (s, {}, lst))
    o.rec("docs.values", (200, {}, {}), value={d["id"]: {"title": d["title"], "created": d["created"], "correspondent": d["correspondent"], "document_type": d["document_type"], "tags": sorted(d["tags"]),
                                                          "pages": d["page_count"], "mime": d["mime_type"], "asn": d["archive_serial_number"], "orig": d["original_file_name"], "archived": bool(d["archived_file_name"])} for d in docs})
    o.rec("docs.content", (200, {}, {}), value={"sim:" + str(d["id"]): d["content"] for d in docs})
    first = docs[0]["id"] if docs else 1
    S("doc.get", "GET", f"/api/documents/{first}/")
    S("doc.get_full_perms", "GET", f"/api/documents/{first}/?full_perms=true")
    S("doc.get_404", "GET", "/api/documents/9999/")
    S("doc.metadata", "GET", f"/api/documents/{first}/metadata/")
    S("doc.suggestions", "GET", f"/api/documents/{first}/suggestions/")
    S("doc.history", "GET", f"/api/documents/{first}/history/")
    S("doc.root", "GET", f"/api/documents/{first}/root/")
    S("doc.share_links_empty", "GET", f"/api/documents/{first}/share_links/")
    for kind in ("download", "preview", "thumb"):
        s, h, b = c.req("GET", f"/api/documents/{first}/{kind}/", raw=True)
        o.rec(f"doc.{kind}", (s, h, {}), value={"status": s, "ctype": (h.get("Content-Type") or "").split(";")[0], "nonempty": len(b) > 100})
    s, h, b = c.req("GET", f"/api/documents/{first}/download/?original=true", raw=True)
    o.rec("doc.download_original", (s, h, {}), value={"status": s, "ctype": (h.get("Content-Type") or "").split(";")[0]})
    s, h, b = c.req("GET", f"/api/documents/{first}/download/", raw=True, headers={"Range": "bytes=0-9"})
    o.rec("doc.download_range", (s, h, {}), value={"status": s, "len": len(b)})
    # filters / search: compare the sets of matching document ids
    queries = {
        "all": "", "title_icontains": "title__icontains=mietvertrag", "tag_all": "tags__id__all=1", "tag_in": "tags__id__in=1,2", "tag_none": "tags__id__none=1", "is_tagged": "is_tagged=1", "not_tagged": "is_tagged=0",
        "corr": "correspondent__id=1", "corr_none": "correspondent__id__none=1", "corr_isnull": "correspondent__isnull=1", "dtype": "document_type__id=1", "dtype_isnull": "document_type__isnull=1",
        "inbox": "is_in_inbox=true", "asn": "archive_serial_number=42", "asn_isnull": "archive_serial_number__isnull=1", "created_gt": "created__date__gt=2025-01-01", "created_lt": "created__date__lt=2024-12-31",
        "created_year": "created__year=2024", "added_gt": "added__date__gt=2020-01-01", "mime": "mime_type=application/pdf", "title_content": "title_content=Büroschränke", "content_icontains": "content__icontains=zahnarzt",
        "text_de": "text=rechnung", "text_two": "text=stadtwerke%20strom", "title_search": "title_search=mietvertrag", "query_word": "query=Stadtwerke", "query_phrase": "query=%22Sehr%20geehrte%22",
        "query_prefix": "query=rechn*", "query_and": "query=stadtwerke%20AND%20strom", "query_not": "query=rechnung%20NOT%20acme", "query_field": "query=correspondent:stadtwerke", "query_umlaut": "query=m%C3%BCnchen",
        "query_created_range": "query=created:%5B2025-01-01%20to%202025-12-31%5D", "query_added_now": "query=added:%5B-1%20week%20to%20now%5D", "owner": f"owner__id={admin}", "id_in": "id__in=1,2,3", "id_none": "id__none=1",
        "has_cf": "has_custom_fields=1", "no_cf": "has_custom_fields=0", "dupes": "has_duplicates=1",
    }
    qres = {}
    for name, q in queries.items():
        q = urllib.parse.quote(q, safe="=&%,:*[]")
        s, _, j = c.req("GET", f"/api/documents/?{q}&ordering=id&fields=id&page_size=100")
        qres[name] = (s, sorted(r["id"] for r in j["results"]) if s == 200 else j)
    o.rec("docs.query_results", (200, {}, {}), value=qres)
    S("docs.search_shape", "GET", "/api/documents/?query=Rechnung&page_size=2")
    S("docs.more_like", "GET", f"/api/documents/?more_like_id={first}&fields=id")
    S("docs.fields_param", "GET", "/api/documents/?fields=id,title&page_size=2")
    S("docs.truncate", "GET", "/api/documents/?truncate_content=true&page_size=1")
    S("docs.ordering_title", "GET", "/api/documents/?ordering=title&fields=id")
    S("docs.ordering_neg_created", "GET", "/api/documents/?ordering=-created&fields=id")
    S("docs.page2", "GET", "/api/documents/?page=2&page_size=3&ordering=id")
    S("docs.page_bad", "GET", "/api/documents/?page=999")
    S("docs.selection_data_param", "GET", "/api/documents/?include_selection_data=true&page_size=1&fields=id")
    S("search.autocomplete", "GET", "/api/search/autocomplete/?term=rech&limit=5")
    S("search.global", "GET", "/api/search/?query=Stadtwerke")
    S("search.global_empty", "GET", "/api/search/?query=")
    # ---------------------------------------------------------------- document edits
    S("doc.patch_title", "PATCH", f"/api/documents/{first}/", {"title": "Neuer Titel"})
    S("doc.patch_tags", "PATCH", f"/api/documents/{first}/", {"tags": [1, 2], "correspondent": 1, "document_type": 1, "storage_path": 1})
    S("doc.patch_created", "PATCH", f"/api/documents/{first}/", {"created": "2024-05-06"})
    S("doc.patch_created_dt", "PATCH", f"/api/documents/{first}/", {"created": "2024-05-07T00:00:00+02:00"})
    S("doc.patch_bad_tag", "PATCH", f"/api/documents/{first}/", {"tags": [999]})
    S("doc.patch_bad_corr", "PATCH", f"/api/documents/{first}/", {"correspondent": 999})
    S("doc.patch_asn", "PATCH", f"/api/documents/{first}/", {"archive_serial_number": 100})
    S("doc.patch_asn_dup", "PATCH", "/api/documents/2/", {"archive_serial_number": 100})
    S("doc.put", "PUT", "/api/documents/2/", {"title": "Per PUT", "tags": [], "correspondent": None, "document_type": None, "storage_path": None, "created": "2024-01-02", "archive_serial_number": None})
    cf_vals = {"string": "text", "url": "https://example.org", "date": "2025-01-31", "boolean": True, "integer": 7, "float": 1.5, "monetary": "EUR12.50", "documentlink": [2], "longtext": "lang\ntext"}
    body = {"custom_fields": [{"field": cf_ids[t], "value": v} for t, v in cf_vals.items() if cf_ids.get(t)]}
    S("doc.patch_cf", "PATCH", f"/api/documents/{first}/", body)
    S("doc.patch_cf_bad", "PATCH", f"/api/documents/{first}/", {"custom_fields": [{"field": cf_ids["integer"], "value": "abc"}]})
    S("doc.get_after_cf", "GET", f"/api/documents/{first}/")
    S("doc.cf_filter_exact", "GET", f"/api/documents/?custom_field_query=" + urllib.parse.quote(json.dumps(["cf_integer", "exact", 7])) + "&fields=id")
    S("doc.cf_filter_range", "GET", f"/api/documents/?custom_field_query=" + urllib.parse.quote(json.dumps(["AND", [["cf_integer", "gt", 5], ["cf_string", "icontains", "tex"]]])) + "&fields=id")
    S("note.add", "POST", f"/api/documents/{first}/notes/", {"note": "Erste Notiz"})
    S("note.list", "GET", f"/api/documents/{first}/notes/")
    S("note.add_blank", "POST", f"/api/documents/{first}/notes/", {"note": ""})
    S("share.create", "POST", "/api/share_links/", {"document": first, "file_version": "archive"})
    S("share.list", "GET", "/api/share_links/")
    sl = c.req("GET", "/api/share_links/")[2]
    slug = (sl["results"][0]["slug"] if isinstance(sl, dict) and sl.get("results") else (sl[0]["slug"] if isinstance(sl, list) and sl else None))
    if slug:
        s, h, b = c.req("GET", f"/share/{slug}", raw=True, token=None)
        o.rec("share.public", (s, h, {}), value={"status": s, "ctype": (h.get("Content-Type") or "").split(";")[0], "nonempty": len(b) > 100})
    S("view.create", "POST", "/api/saved_views/", {"name": "Rechnungen", "sort_field": "created", "sort_reverse": True, "filter_rules": [{"rule_type": 6, "value": "1"}], "page_size": 25})
    S("view.list", "GET", "/api/saved_views/")
    S("view.list_v9", "GET", "/api/saved_views/", accept="application/json; version=9")
    # ---------------------------------------------------------------- bulk operations
    bulk = lambda name, method, params, docs_=None: S(name, "POST", "/api/documents/bulk_edit/", {"documents": docs_ or [3, 4], "method": method, "parameters": params})
    bulk("bulk.set_correspondent", "set_correspondent", {"correspondent": 2})
    bulk("bulk.set_document_type", "set_document_type", {"document_type": 1})
    bulk("bulk.set_storage_path", "set_storage_path", {"storage_path": 1})
    bulk("bulk.add_tag", "add_tag", {"tag": 2})
    bulk("bulk.remove_tag", "remove_tag", {"tag": 2})
    bulk("bulk.modify_tags", "modify_tags", {"add_tags": [1], "remove_tags": [2]})
    bulk("bulk.modify_custom_fields", "modify_custom_fields", {"add_custom_fields": {str(cf_ids["integer"]): 3}, "remove_custom_fields": []})
    bulk("bulk.set_permissions", "set_permissions", {"set_permissions": {"view": {"users": [erika], "groups": []}, "change": {"users": [], "groups": []}}, "owner": admin})
    bulk("bulk.unknown_method", "frobnicate", {})
    S("bulk.missing_docs", "POST", "/api/documents/bulk_edit/", {"documents": [9999], "method": "add_tag", "parameters": {"tag": 1}})
    S("bulk.select_all", "POST", "/api/documents/bulk_edit/", {"all": True, "filters": {"tags__id__all": "1"}, "method": "add_tag", "parameters": {"tag": 2}})
    S("selection_data", "POST", "/api/documents/selection_data/", {"documents": [3, 4]})
    s, h, b = c.req("POST", "/api/documents/bulk_download/", {"documents": [3, 4], "content": "both", "compression": "deflated"}, raw=True)
    try:
        names = sorted(zipfile.ZipFile(io.BytesIO(b)).namelist()) if s == 200 else None
    except Exception as e:
        names = repr(e)
    o.rec("bulk_download", (s, h, {}), value={"status": s, "ctype": (h.get("Content-Type") or "").split(";")[0], "n_files": len(names) if isinstance(names, list) else names})
    S("bulk_objects.permissions", "POST", "/api/bulk_edit_objects/", {"objects": [1], "object_type": "tags", "operation": "set_permissions", "permissions": {"view": {"users": [], "groups": []}, "change": {"users": [], "groups": []}}})
    S("bulk_objects.bad_type", "POST", "/api/bulk_edit_objects/", {"objects": [1], "object_type": "nope", "operation": "delete"})
    # PDF operations on a 2-page scan (id 6) and merge
    s, _, l2 = c.req("GET", "/api/documents/?fields=id,page_count&ordering=id&page_size=100")
    pdf2 = next((d["id"] for d in l2["results"] if d.get("page_count") == 2), None)
    if pdf2:
        S("op.rotate", "POST", "/api/documents/rotate/", {"documents": [pdf2], "degrees": 90})
        S("op.rotate_bad", "POST", "/api/documents/rotate/", {"documents": [pdf2], "degrees": 45})
        S("op.edit_pdf", "POST", "/api/documents/edit_pdf/", {"documents": [pdf2], "operations": [{"page": 2, "rotate": 0, "doc": 0}, {"page": 1, "rotate": 0, "doc": 0}]})
        S("op.merge", "POST", "/api/documents/merge/", {"documents": [pdf2, 5]})
        S("op.legacy_split", "POST", "/api/documents/bulk_edit/", {"documents": [pdf2], "method": "split", "parameters": {"pages": "1-1,2-2"}})
        S("op.delete_pages_legacy", "POST", "/api/documents/bulk_edit/", {"documents": [pdf2], "method": "delete_pages", "parameters": {"pages": [2]}})
    S("op.reprocess", "POST", "/api/documents/reprocess/", {"documents": [3]})
    S("op.reprocess_legacy", "POST", "/api/documents/bulk_edit/", {"documents": [3], "method": "reprocess", "parameters": {}})
    time.sleep(25)  # let queued operations finish
    S("tasks.after_ops", "GET", "/api/tasks/?page_size=100")
    s, _, l3 = c.req("GET", "/api/documents/?fields=id,title,page_count&ordering=id&page_size=100")
    o.rec("docs.after_ops", (s, {}, {}), value={"count": l3["count"] if s == 200 else None, "pages": {d["id"]: d["page_count"] for d in l3["results"]} if s == 200 else None})
    # ---------------------------------------------------------------- permissions as the second user
    s, _, tj = c.req("POST", "/api/token/", {"username": "erika", "password": "Muster-Passwort-9"}, token=None)
    if s == 200:
        e = Client(c.base); e.token = tj["token"]
        s, _, l = e.req("GET", "/api/documents/?fields=id&ordering=id&page_size=100")
        o.rec("perm.erika_list", (s, {}, l), value=sorted(r["id"] for r in l["results"]) if s == 200 else None)
        o.rec("perm.erika_get_shared", e.req("GET", "/api/documents/3/"))
        o.rec("perm.erika_get_private", e.req("GET", "/api/documents/1/"))
        o.rec("perm.erika_patch_shared", e.req("PATCH", "/api/documents/3/", {"title": "x"}))
        o.rec("perm.erika_create_tag", e.req("POST", "/api/tags/", {"name": "nein"}))
        o.rec("perm.erika_delete_doc", e.req("DELETE", "/api/documents/3/"))
        o.rec("perm.erika_users", e.req("GET", "/api/users/"))
        o.rec("perm.erika_ui_settings", e.req("GET", "/api/ui_settings/"))
        o.rec("perm.erika_statistics", e.req("GET", "/api/statistics/"))
        o.rec("perm.erika_tasks", e.req("GET", "/api/tasks/"))
        o.rec("perm.erika_tags", e.req("GET", "/api/tags/"))
        o.rec("perm.erika_download_shared", e.req("GET", "/api/documents/3/download/", raw=True)[:2] + ({},))
        o.rec("perm.erika_bulk", e.req("POST", "/api/documents/bulk_edit/", {"documents": [3], "method": "add_tag", "parameters": {"tag": 1}}))
    # ---------------------------------------------------------------- trash
    S("doc.delete", "DELETE", "/api/documents/4/")
    S("trash.list", "GET", "/api/trash/")
    S("doc.get_deleted", "GET", "/api/documents/4/")
    S("trash.restore", "POST", "/api/trash/", {"documents": [4], "action": "restore"})
    S("doc.delete2", "DELETE", "/api/documents/4/")
    S("trash.empty", "POST", "/api/trash/", {"documents": [4], "action": "empty"})
    S("storage_path.test", "POST", "/api/storage_paths/test/", {"path": "{{ created_year }}/{{ title }}", "document": 3})
    S("trash.not_deleted", "POST", "/api/trash/", {"documents": [1], "action": "restore"})
    S("trash.bad_action", "POST", "/api/trash/", {"documents": [4], "action": "nope"})
    S("doc.after_purge", "GET", "/api/documents/4/")
    # ---------------------------------------------------------------- misc
    S("stats", "GET", "/api/statistics/")
    S("next_asn", "GET", "/api/documents/next_asn/")
    S("logs", "GET", "/api/logs/")
    for ep in ("mail_accounts", "mail_rules", "workflows", "workflow_triggers", "workflow_actions", "processed_mail", "share_link_bundles", "ocr_templates"):
        S(f"stub.{ep}", "GET", f"/api/{ep}/")
    S("profile.totp_get", "GET", "/api/profile/totp/")
    S("profile.gen_token", "POST", "/api/profile/generate_auth_token/")
    S("profile.patch", "PATCH", "/api/profile/", {"first_name": "Admin", "last_name": "Istrator"})
    S("user.patch", "PATCH", f"/api/users/{erika}/", {"last_name": "Beispiel"})
    S("user.delete", "DELETE", f"/api/users/{erika}/")
    S("tag.delete", "DELETE", "/api/tags/2/")
    S("tag.delete_404", "DELETE", "/api/tags/2/")
    S("cf.delete", "DELETE", f"/api/custom_fields/{cf_ids['string']}/")


def main():
    results = {}
    for label, base in (("ref", REF), ("ours", OURS)):
        o = Obs()
        c = Client(base)
        t0 = time.time()
        try:
            scenario(c, o)
        except Exception as e:
            import traceback; traceback.print_exc()
            o["__crash__"] = {"status": 0, "shape": repr(e), "value": None, "headers": {}}
        results[label] = o
        print(f"[{label}] {len(o)} observations in {time.time() - t0:.0f}s", file=sys.stderr)
    json.dump(results, open("/tmp/e2e_results.json", "w"), indent=1, default=str)
    report(results["ref"], results["ours"])


def report(ref, ours):
    ok = bad = 0
    sections = {"status": [], "shape": [], "value": []}
    for name in ref:
        if name not in ours:
            sections["status"].append(f"{name}: not run on whitepaper"); bad += 1; continue
        r, w = ref[name], ours[name]
        issues = []
        if r["status"] != w["status"]:
            sections["status"].append(f"{name}: HTTP {r['status']} (paperless) vs {w['status']} (whitepaper)")
            issues.append("status")
        else:
            for path, kind, rv, wv in diff_shape(r["shape"], w["shape"]):
                if kind != "extra in whitepaper":
                    sections["shape"].append(f"{name}{path}: {kind} (paperless={rv!r}, whitepaper={wv!r})")
                    issues.append("shape")
        rv, wv = r["value"], w["value"]
        if rv is not None or wv is not None:
            def cmp(k, a, b):
                if isinstance(a, dict) and isinstance(b, dict):
                    for kk in sorted({*a, *b}, key=str):
                        cmp(f"{k}.{kk}", a.get(kk), b.get(kk))
                elif k.split(".")[-1].startswith("sim:") or ".sim:" in k:
                    sc = sim(a, b)
                    if sc < 0.9:
                        sections["value"].append(f"{name}.{k}: text similarity {sc} < 0.9\n      paperless: {str(a)[:90]!r}\n      whitepaper: {str(b)[:90]!r}"); issues.append("value")
                elif json.loads(json.dumps(a, default=str)) != json.loads(json.dumps(b, default=str)):
                    sections["value"].append(f"{name}.{k}: paperless={str(a)[:100]} whitepaper={str(b)[:100]}"); issues.append("value")
            cmp("", rv, wv)
        if issues: bad += 1
        else: ok += 1
    print(f"\n==== {ok} observations identical, {bad} with differences, {len(ref)} total ====")
    for sec, items in sections.items():
        print(f"\n## {sec} differences ({len(items)})")
        for i in items:
            print("  -", i)


if __name__ == "__main__":
    main()
