#!/usr/bin/env python3
"""Route-parity check: every paperless-ngx 3.6 API route (from src/paperless/urls.py and the DRF viewset
actions) must exist, i.e. never answer 404/405 for the listed method.  Usage: routes_check.py URL USER PASS"""
import json, sys, urllib.request, urllib.error
base, user, pw = (sys.argv + ["http://localhost:8000", "admin", "admin"][len(sys.argv) - 1:])[1:4]
def call(method, path, token=None, body=None):
    req = urllib.request.Request(base + path, method=method, data=json.dumps(body).encode() if body is not None else None,
                                 headers={"Content-Type": "application/json", "Accept": "application/json; version=10", **({"Authorization": "Token " + token} if token else {})})
    try:
        with urllib.request.urlopen(req) as r: return r.status, r.read()
    except urllib.error.HTTPError as e: return e.code, e.read()
tok = json.loads(call("POST", "/api/token/", body={"username": user, "password": pw})[1])["token"]
LIST = "correspondents document_types documents logs tags saved_views storage_paths tasks users groups mail_accounts mail_rules share_link_bundles share_links workflow_triggers workflow_actions workflows custom_fields ocr_templates config processed_mail".split()
ROUTES = [("GET", f"/api/{n}/") for n in LIST] + [("GET", f"/api/{n}/1/") for n in "tags correspondents document_types storage_paths saved_views custom_fields users groups".split()]
ROUTES += [("POST", p) for p in ("/api/token/", "/api/documents/post_document/", "/api/documents/bulk_edit/", "/api/documents/delete/", "/api/documents/reprocess/", "/api/documents/rotate/",
           "/api/documents/merge/", "/api/documents/merge_as_versions/", "/api/documents/edit_pdf/", "/api/documents/remove_password/", "/api/documents/run_zone_ocr/",
           "/api/documents/bulk_download/", "/api/documents/selection_data/", "/api/bulk_edit_objects/", "/api/trash/", "/api/tasks/acknowledge/", "/api/tasks/run/",
           "/api/profile/generate_auth_token/", "/api/ui_settings/", "/api/mail_accounts/test/")]
ROUTES += [("GET", p) for p in ("/api/", "/api/search/", "/api/search/autocomplete/", "/api/statistics/", "/api/remote_version/", "/api/release_notes/", "/api/ui_settings/", "/api/profile/",
           "/api/status/", "/api/trash/", "/api/schema/", "/api/documents/next_asn/", "/api/tasks/summary/", "/api/tasks/status_counts/", "/api/tasks/active/",
           "/api/profile/totp/", "/api/profile/social_account_providers/", "/api/config/1/")]
# per-document actions (need an existing document id; skipped when the archive is empty)
docs = json.loads(call("GET", "/api/documents/?page_size=1&fields=id", tok)[1])["results"]
if docs:
    d = docs[0]["id"]
    ROUTES += [("GET", f"/api/documents/{d}/{a}/") for a in "download preview thumb metadata suggestions history notes share_links root".split()]
    ROUTES += [("POST", f"/api/documents/{d}/{a}/") for a in ("update_version", "email")]
bad = 0
for m, p in ROUTES:
    code, _ = call(m, p, tok, {} if m == "POST" else None)
    if code in (404, 405) and not (code == 404 and p.rstrip("/").split("/")[-1].isdigit()):
        print(f"MISSING {m} {p} -> {code}"); bad += 1
print(f"{len(ROUTES)} routes checked, {bad} missing")
sys.exit(1 if bad else 0)
