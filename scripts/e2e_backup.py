#!/usr/bin/env python3
"""End-to-end backup test against a real Proxmox Backup Server and the local target.
usage: e2e_backup.py WHITEPAPER_URL ADMIN_PASS PBS_REPOSITORY PBS_FINGERPRINT PBS_PASSWORD [WHITEPAPER_BIN]"""
import json, os, subprocess, sys, time, urllib.request, urllib.error, tempfile, hashlib
base, admin_pw, repo, fp, pbs_pw = sys.argv[1:6]
BIN = sys.argv[6] if len(sys.argv) > 6 else "./target/release/whitepaper"
ok = bad = 0
def check(name, cond, extra=""):
    global ok, bad
    print(("PASS  " if cond else "FAIL  ") + name + ("" if cond else "  " + str(extra)))
    ok += bool(cond); bad += not cond
def api(method, path, body=None, token=None):
    r = urllib.request.Request(base + path, method=method, data=json.dumps(body).encode() if body is not None else None,
        headers={"Content-Type": "application/json", "Accept": "application/json; version=10", **({"Authorization": "Token " + token} if token else {})})
    try:
        with urllib.request.urlopen(r, timeout=120) as resp: return resp.status, json.loads(resp.read() or "null")
    except urllib.error.HTTPError as e:
        try: return e.code, json.loads(e.read())
        except Exception: return e.code, None
s, j = api("POST", "/api/token/", {"username": "admin", "password": admin_pw}); tok = j["token"]
def wait_run(prev):
    for _ in range(180):
        s, runs = api("GET", "/api/backup/runs/", token=tok)
        if runs and runs[0]["id"] != prev and runs[0]["status"] != "running": return runs[0]
        time.sleep(1)
def last_id():
    s, runs = api("GET", "/api/backup/runs/", token=tok); return runs[0]["id"] if runs else 0

# --- admin only
s, j = api("GET", "/api/backup/"); check("backup API needs authentication", s == 401)
s, j = api("GET", "/api/backup/", token=tok); check("settings readable by the administrator", s == 200 and j["pbs_client"] is not None, j)
check("proxmox-backup-client is available", j["pbs_client"] and "client version" in j["pbs_client"])

# --- settings validation: manual fingerprint is mandatory and checked for format
s, j = api("PATCH", "/api/backup/", {"settings": {"pbs": {"enabled": True, "repository": repo, "fingerprint": "not-a-fingerprint"}}}, tok)
check("a malformed certificate fingerprint is refused", s == 400 and "fingerprint" in json.dumps(j), (s, j))
s, j = api("PATCH", "/api/backup/", {"settings": {"pbs": {"enabled": True, "repository": "datastore-only", "fingerprint": fp}}}, tok)
check("a malformed repository is refused", s == 400, (s, j))

# --- connection test: wrong fingerprint is rejected, right one accepted (no trust on first use)
wrong = ":".join(["00"] * 32)
api("PATCH", "/api/backup/", {"secrets": {"pbs_password": pbs_pw}}, tok)
s, j = api("POST", "/api/backup/pbs/test/", {"pbs": {"repository": repo, "fingerprint": wrong}}, tok)
check("wrong fingerprint: connection refused with a helpful message", s == 200 and j["ok"] is False and "fingerprint" in j["error"].lower(), j)
s, j = api("POST", "/api/backup/pbs/test/", {"pbs": {"repository": repo, "fingerprint": fp}}, tok)
check("correct fingerprint: connection works", s == 200 and j["ok"] is True, j)
s, j = api("PATCH", "/api/backup/", {"secrets": {"pbs_password": "wrong-password"}}, tok)
s, j = api("POST", "/api/backup/pbs/test/", {"pbs": {"repository": repo, "fingerprint": fp}}, tok)
check("wrong password: clear error", j["ok"] is False and "permission" in j["error"].lower(), j)
api("PATCH", "/api/backup/", {"secrets": {"pbs_password": pbs_pw}}, tok)

# --- data to protect
for i in range(3):
    pass
docs_before = api("GET", "/api/documents/?page_size=1&fields=id", token=tok)[1]["count"]

# --- plain PBS backup + local backup in one run
lt = tempfile.mkdtemp(prefix="wp-local-backups-")
s, j = api("PATCH", "/api/backup/", {"settings": {"local": {"enabled": True, "dir": lt, "keep_last": 2}, "pbs": {"enabled": True, "repository": repo, "fingerprint": fp, "backup_id": "wp-e2e", "encrypt": False}}}, tok)
check("settings saved", s == 200, j)
prev = last_id(); s, j = api("POST", "/api/backup/run/", {}, tok); check("manual run accepted", s == 202, (s, j))
r = wait_run(prev)
check("run finished successfully on both targets", r and r["status"] == "success" and len(r["targets"]) == 2, r)
local = next((t for t in r["targets"] if t["target"] == "local"), {}); pbs = next((t for t in r["targets"] if t["target"] == "pbs"), {})
check("local archive verified after writing", local.get("verified") is True and local.get("size", 0) > 0, local)
check("PBS snapshot created, not encrypted", pbs.get("snapshot", "").startswith("host/wp-e2e/") and pbs.get("encrypted") is False, pbs)
s, snaps = api("GET", "/api/backup/pbs/snapshots/", token=tok)
check("snapshot is listed from the server", s == 200 and len(snaps) >= 1 and snaps[0]["encrypted"] is False, (s, snaps))

# --- encrypted PBS backup
s, j = api("POST", "/api/backup/pbs/key/", {"action": "create"}, tok)
check("encryption key created and returned once", s == 200 and '"fingerprint"' in j["key"] and j["status"]["exists"], j)
keytext = j["key"]
s, j = api("POST", "/api/backup/pbs/key/", {"action": "create"}, tok); check("a second key is refused (would orphan old backups)", s == 400, (s, j))
api("PATCH", "/api/backup/", {"settings": {"pbs": {"encrypt": True}}}, tok)
prev = last_id(); api("POST", "/api/backup/run/", {"target": "pbs"}, tok); r = wait_run(prev)
check("encrypted run succeeded", r and r["status"] == "success" and r["targets"][0]["encrypted"] is True, r)
s, snaps = api("GET", "/api/backup/pbs/snapshots/", token=tok)
enc = [x for x in snaps if x["encrypted"]]
check("server stores the snapshot encrypted with our key fingerprint", len(enc) == 1 and enc[0]["key_fingerprint"], snaps)

# --- local encrypted archive (age passphrase)
api("PATCH", "/api/backup/", {"secrets": {"local_passphrase": "korrekt-pferd-batterie-heftklammer"}, "settings": {"pbs": {"enabled": False}}}, tok)
prev = last_id(); api("POST", "/api/backup/run/", {"target": "local"}, tok); r = wait_run(prev)
check("encrypted local archive written and verified", r and r["status"] == "success" and r["targets"][0]["encrypted"], r)
s, files = api("GET", "/api/backup/local/", token=tok)
check("retention keeps the newest 2 archives", len(files) == 2, files)
enc_name = next(f["name"] for f in files if f["encrypted"])
s, rep = api("POST", f"/api/backup/local/{enc_name}/verify/", {}, tok); check("verify endpoint reads the whole archive", rep.get("ok") is True, rep)
s, _ = api("GET", "/api/backup/local/..%2Fetc%2Fpasswd/download/", token=tok); check("no path traversal on download", s == 404, s)

# --- scheduler: a schedule whose time has passed today runs once, automatically
import datetime
due = (datetime.datetime.now() - datetime.timedelta(minutes=1)).strftime("%H:%M")
prev = last_id()
api("PATCH", "/api/backup/", {"settings": {"schedule": {"enabled": True, "time": due, "weekdays": []}, "local": {"enabled": True}, "pbs": {"enabled": False}}}, tok)
r = wait_run(prev)
check("scheduled backup starts by itself once the time has passed", r and r["trigger"] == "schedule" and r["status"] == "success", r)
n_runs = len(api("GET", "/api/backup/runs/", token=tok)[1]); time.sleep(40)
check("and does not repeat the same day", len(api("GET", "/api/backup/runs/", token=tok)[1]) == n_runs)
api("PATCH", "/api/backup/", {"settings": {"schedule": {"enabled": False}}}, tok)

# --- restore from the plain PBS snapshot, from the encrypted one (needs the key), and from the local archive
env = {**os.environ, "PAPERLESS_BACKUP_PBS_PASSWORD": pbs_pw, "PAPERLESS_DATA_DIR": tempfile.mkdtemp(), "PAPERLESS_MEDIA_ROOT": tempfile.mkdtemp()}
plain = next(x for x in snaps if not x["encrypted"])["snapshot"]
def restore(*args):
    return subprocess.run([BIN, "restore", *args], env=env, capture_output=True, text=True)
to1 = tempfile.mkdtemp(); p = restore("--pbs-snapshot", plain, "--repository", repo, "--fingerprint", fp, "--to", to1)
check("restore of the plain snapshot works", p.returncode == 0 and os.path.exists(to1 + "/data/whitepaper.db"), p.stderr[-300:] + p.stdout[-200:])
to2 = tempfile.mkdtemp(); p = restore("--pbs-snapshot", enc[0]["snapshot"], "--repository", repo, "--fingerprint", fp, "--to", to2)
check("encrypted snapshot cannot be restored without the key", p.returncode != 0 and "key" in (p.stderr + p.stdout).lower(), p.stderr[-300:])
kf = tempfile.mktemp(); open(kf, "w").write(keytext)
p = restore("--pbs-snapshot", enc[0]["snapshot"], "--repository", repo, "--fingerprint", fp, "--keyfile", kf, "--to", to2)
check("encrypted snapshot restores with the key file", p.returncode == 0 and os.path.exists(to2 + "/data/whitepaper.db"), p.stderr[-300:])
p = restore("--pbs-snapshot", plain, "--repository", repo, "--fingerprint", wrong, "--to", tempfile.mkdtemp())
check("restore refuses a wrong fingerprint", p.returncode != 0 and "fingerprint" in (p.stderr + p.stdout).lower(), p.stderr[-200:])
passfile = tempfile.mktemp(); open(passfile, "w").write("korrekt-pferd-batterie-heftklammer")
to3 = tempfile.mkdtemp(); p = restore("--from", os.path.join(lt, enc_name), "--passphrase-file", passfile, "--to", to3)
check("local encrypted archive restores with the passphrase", p.returncode == 0 and os.path.exists(to3 + "/data/whitepaper.db"), p.stderr[-300:])
p = restore("--from", os.path.join(lt, enc_name), "--passphrase-file", passfile, "--to", to3)
check("restore refuses to overwrite existing data", p.returncode != 0 and "already contains data" in (p.stderr + p.stdout), p.stderr[-200:])

# --- restored database is the live one
import sqlite3
for d in (to1, to2, to3):
    if not os.path.exists(d + "/data/whitepaper.db"): check("restored database present in " + d, False); continue
    c = sqlite3.connect(d + "/data/whitepaper.db"); n = c.execute("select count(*) from documents where deleted_at is null").fetchone()[0]
    check(f"restored database has all {docs_before} documents ({os.path.basename(d)})", n == docs_before, n)
print(f"\n{ok} passed, {bad} failed"); sys.exit(1 if bad else 0)
