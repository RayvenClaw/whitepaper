#!/usr/bin/env python3
"""How well and at what cost does whitepaper file documents by itself? Measured from outside, so any version can be compared.

    scripts/bench_filing.py NAME=PATH/TO/whitepaper [NAME=PATH …] [--part dev|test] [--only receipts,scans,news,newswire] [--json FILE]

Each program gets an empty archive of its own, takes in documents that are filed already, learns, and then has to file
others it has never seen. The documents are real and public; they are downloaded once, at a fixed state, checked, and never
become part of this repository:

  receipts  626 scanned receipts with what a text recognition read in them, their shop and date (ICDAR 2019 SROIE,
            github.com/zzzDavid/ICDAR-2019-SROIE). Most shops are there once or twice, as with letters at home. Once more with
            shops that go by names which are in no text, like "Landlord": then only their other receipts can tell
  scans     3482 scanned letters, memos, forms, reports and the like in ten types, from the files of tobacco companies, with
            all the errors text recognition makes (QS-OCR-Small, github.com/Quicksign/ocrized-text-dataset, made from
            Tobacco3482), 100, 500 and 2000 of them filed
  news      German newspaper articles in nine sections (10kGNAD, github.com/tblock/10kGNAD), 100, 300 and
            2000 of them filed
  newswire  English messages with 0 to 15 of 90 subjects (Reuters-21578, for research only), 1500 of them filed

Documents fall into their parts by a checksum of their name. Improve things with `--part dev`, and look at `test` only for
the result: what was tuned until it fitted proves nothing. Needs Python 3 and Linux, nothing else.
"""
import argparse, collections, csv, hashlib, io, json, os, re, shutil, socket, subprocess, sys, tempfile, time
import tarfile, urllib.error, urllib.request, zipfile
from concurrent.futures import ThreadPoolExecutor

CACHE = os.path.expanduser(os.environ.get("BENCH_CACHE", "~/.cache/whitepaper-bench"))
SOURCES = {
    "sroie.zip": ("https://codeload.github.com/zzzDavid/ICDAR-2019-SROIE/zip/27be4271b251c256f695acbade9a801bffe85994", "9391e92d36a29fd639c8f56933b956640a43371e835f2581bb424aa9cdc8ce9a"),
    "scans.tar.gz": ("https://github.com/Quicksign/ocrized-text-dataset/releases/download/v1.0/QS-OCR-small.tar.gz", "9fb802036a2d95159a2fcb7c7bcd35ccbcc6d590f1cf39e7229a4fa9ee608b76"),
    "articles.csv": ("https://raw.githubusercontent.com/tblock/10kGNAD/da845fe4a16f02a8de10903ffbc636d1c8d21862/articles.csv", "6db4629272e2064f7ce8cc099052cb7fb3a7bfc7e77971791cd951cef496f141"),
    "reuters.zip": ("https://raw.githubusercontent.com/nltk/nltk_data/550b6625bcef1f2abff2ff770a5a0d272c9c6b2a/packages/corpora/reuters.zip", "3390b9631a1e90abdb2c0d072dd98031aaa1e68b13e6b9c33973ff7cc5535a5c"),
}


def source(name):
    path = os.path.join(CACHE, name)
    if not os.path.exists(path):
        os.makedirs(CACHE, exist_ok=True)
        print(f"downloading {name} …", file=sys.stderr)
        with urllib.request.urlopen(SOURCES[name][0]) as r, open(path + ".part", "wb") as f:
            shutil.copyfileobj(r, f)
        os.rename(path + ".part", path)
    if (got := content_sum(path)) != SOURCES[name][1]:
        sys.exit(f"{path} is not what was measured with: {got}")
    return path


def content_sum(path):
    """Of an archive the files in it: how they are packed may change."""
    h = hashlib.sha256()
    if path.endswith(".zip"):
        with zipfile.ZipFile(path) as z:
            for i in sorted(z.infolist(), key=lambda i: i.filename):
                h.update(f"{i.filename} {i.CRC} {i.file_size}\n".encode())
    else:
        with open(path, "rb") as f:
            shutil.copyfileobj(f, type("Sink", (), {"write": staticmethod(h.update)}))
    return h.hexdigest()


def place(name):
    """A number from 0 to 1 that is always the same for a name."""
    return int(hashlib.sha256(name.encode()).hexdigest()[:12], 16) / 16**12


def parts(docs, part, filed=None, new=None):
    """60 % may be filed, 20 % each are for `dev` and `test`."""
    docs = sorted(docs, key=lambda d: place(d["name"]))
    known = [d for d in docs if place(d["name"]) < 0.6]
    low = 0.6 if part == "dev" else 0.8
    return known[:filed], [d for d in docs if low <= place(d["name"]) < low + 0.2][:new]


def day(written):
    """What a person reads there, as 2018-06-23. All but a few are day first; what is no such date is not asked for."""
    s = written.strip(" ()").lower()
    if m := re.fullmatch(r"(\d{4})[/-]?(\d\d)[/-]?(\d\d)", s):
        y, m, d = map(int, m.groups())
    elif m := re.fullmatch(r"(\d{1,2})[ /.-](\d{1,2}|[a-z]{3})[ /.-](\d{4}|\d\d)", s):
        months = "jan feb mar apr may jun jul aug sep oct nov dec".split()
        d, y = int(m[1]), int(m[3]) % 100 + 2000
        m = months.index(m[2]) + 1 if m[2] in months else int(m[2]) if m[2].isdigit() else 0
        if m > 12 >= d:
            d, m = m, d
    else:
        return None
    return f"{y}-{m:02}-{d:02}" if 1 <= m <= 12 and 1 <= d <= 31 else None


def receipts():
    docs = []
    with zipfile.ZipFile(source("sroie.zip")) as z:
        for n in z.namelist():
            if not re.search(r"/data/key/\d+\.json$", n):
                continue
            key = json.loads(z.read(n))
            box = z.read(n.replace("/key/", "/box/").replace(".json", ".csv")).decode("utf-8", "replace")
            # eight numbers and the text; what stands beside each other is one line
            rows = [l.split(",", 8) for l in box.splitlines() if l.count(",") >= 8]
            lines, at = [], None
            for r in sorted(rows, key=lambda r: int(r[1])):
                if at is None or int(r[1]) - at > (int(r[5]) - int(r[1])) / 2:
                    lines.append([])
                    at = int(r[1])
                lines[-1].append((int(r[0]), r[8]))
            docs.append({
                "name": n.rsplit("/", 1)[1][:-5],
                "text": "\n".join(" ".join(t for _, t in sorted(l)) for l in lines),
                "correspondent": re.sub(r"\s+", " ", key.get("company", "")).strip(" .").upper() or None,
                "date": day(key.get("date", "")),
            })
    return docs


def nameless():
    """The same with names that are in no text."""
    docs = receipts()
    for d in docs:
        if d["correspondent"]:
            d["correspondent"] = "Shop " + hashlib.sha256(d["correspondent"].encode()).hexdigest()[:8]
        d["date"] = None
    return docs


def scans():
    docs = []
    with tarfile.open(source("scans.tar.gz")) as t:
        for f in t:
            if f.isfile() and f.name.endswith(".txt"):
                kind, name = f.name.split("/")[-2:]
                docs.append({"name": name[:-4], "text": t.extractfile(f).read().decode("utf-8", "replace"), "type": kind})
    # some are only a line of what the recognition took for text
    return [d for d in docs if len(d["text"].strip()) > 30]


def news():
    with open(source("articles.csv"), encoding="utf-8", newline="") as f:
        return [
            {"name": f"n{i}", "text": r[1], "type": r[0]}
            for i, r in enumerate(csv.reader(f, delimiter=";", quotechar="'"))
            if len(r) > 1
        ]


def newswire():
    docs = []
    with zipfile.ZipFile(source("reuters.zip")) as z:
        for l in z.read("reuters/cats.txt").decode().splitlines():
            n, *subjects = l.split()
            docs.append({"name": n, "text": z.read(f"reuters/{n}").decode("latin-1"), "tags": subjects})
    return docs


RUNS = {
    "receipts": (receipts, None, None),
    "receipts, names not in the text": (nameless, None, None),
    "scans, 100 filed": (scans, 100, 700),
    "scans, 500 filed": (scans, 500, 700),
    "scans, 2000 filed": (scans, 2000, 700),
    "news, 100 filed": (news, 100, 500),
    "news, 300 filed": (news, 300, 500),
    "news, 2000 filed": (news, 2000, 500),
    "newswire, 1500 filed": (newswire, 1500, 500),
}


class Server:
    def __init__(self, program):
        self.dir = tempfile.mkdtemp(prefix="wp-bench-")
        with socket.socket() as s:
            s.bind(("127.0.0.1", 0))
            port = s.getsockname()[1]
        self.url = f"http://127.0.0.1:{port}"
        env = {k: v for k, v in os.environ.items() if not k.startswith("PAPERLESS_") or k == "PAPERLESS_PDFIUM_LIB"}
        for k, d in [("DATA_DIR", "data"), ("MEDIA_ROOT", "media"), ("CONSUMPTION_DIR", "in")]:
            os.mkdir(f"{self.dir}/{d}")
            env[f"PAPERLESS_{k}"] = f"{self.dir}/{d}"
        env |= {"PAPERLESS_PORT": str(port), "PAPERLESS_BIND_ADDR": "127.0.0.1", "PAPERLESS_ADMIN_USER": "bench", "PAPERLESS_ADMIN_PASSWORD": "bench-only-here", "NO_COLOR": "1"}
        self.log = open(f"{self.dir}/log", "w")
        self.p = subprocess.Popen([program, "serve"], env=env, stdout=self.log, stderr=subprocess.STDOUT)
        self.open = urllib.request.build_opener(urllib.request.ProxyHandler({})).open
        self.token = None
        for _ in range(200):
            try:
                self.token = self.call("POST", "/api/token/", {"username": "bench", "password": "bench-only-here"})["token"]
                return
            except OSError:
                time.sleep(0.1)
        self.close()
        sys.exit(f"{program} does not start")

    def call(self, method, path, body=None, kind="application/json"):
        data = body if isinstance(body, bytes) or body is None else json.dumps(body).encode()
        h = {"Content-Type": kind} | ({"Authorization": f"Token {self.token}"} if self.token else {})
        try:
            with self.open(urllib.request.Request(self.url + path, data, h, method=method), timeout=600) as r:
                b = r.read()
        except urllib.error.HTTPError as e:
            raise RuntimeError(f"{method} {path}: {e.code} {e.read().decode(errors='replace')[:500]}") from None
        return json.loads(b) if b else None

    def upload(self, name, text, **fields):
        b = io.BytesIO()
        for k, vs in fields.items():
            for v in vs if isinstance(vs, list) else [vs]:
                b.write(f'--x\r\nContent-Disposition: form-data; name="{k}"\r\n\r\n{v}\r\n'.encode())
        b.write(f'--x\r\nContent-Disposition: form-data; name="document"; filename="{name}.txt"\r\nContent-Type: text/plain\r\n\r\n'.encode())
        b.write(text.encode() + b"\r\n--x--\r\n")
        for left in (3, 2, 1, 0):
            try:
                return self.call("POST", "/api/documents/post_document/", b.getvalue(), "multipart/form-data; boundary=x")
            except RuntimeError as e:
                # one of some 10,000 small uploads arrives between two looks of the server's form parser (multer 3.1.0), which
                # then takes it for cut off
                if not left or "Error parsing" not in str(e):
                    raise

    def upload_all(self, docs, fields):
        before = self.count()
        with ThreadPoolExecutor(4) as pool:
            list(pool.map(lambda d: self.upload(d["title"], d["text"], title=d["title"], **fields(d)), docs))
        end = time.time() + 600
        while self.count() < before + len(docs):
            if time.time() > end:
                sys.exit(f"{self.count() - before} of {len(docs)} documents taken in; see {self.dir}/log")
            time.sleep(0.2)

    def count(self):
        return self.call("GET", "/api/documents/?page_size=1&fields=id")["count"]

    def cpu(self):
        """Seconds of processor time so far."""
        with open(f"/proc/{self.p.pid}/stat") as f:
            v = f.read().rsplit(")", 1)[1].split()
        return (int(v[11]) + int(v[12])) / os.sysconf("SC_CLK_TCK")

    def peak(self):
        with open(f"/proc/{self.p.pid}/status") as f:
            return int(re.search(r"VmHWM:\s+(\d+)", f.read())[1]) // 1024

    def close(self):
        self.p.terminate()
        self.p.wait()
        self.log.close()
        shutil.rmtree(self.dir, ignore_errors=True)


def run(program, docs, filed, new, part):
    known, asked = parts(docs, part, filed, new)
    seen = set()
    # the same text twice is refused as a duplicate, and would be no test
    fresh = []
    for l in (known, asked):
        fresh.append([d for d in l if d["text"].strip() and not (d["text"] in seen or seen.add(d["text"]))])
    known, asked = fresh
    for d in known + asked:
        d["title"] = "doc-" + d["name"].replace("/", "-")
    s = Server(program)
    try:
        ids = {}
        for kind, field in [("correspondents", "correspondent"), ("document_types", "type"), ("tags", "tags")]:
            names = sorted({n for d in known for n in (d.get(field) if field == "tags" else [d.get(field)]) or [] if n})
            for n in names:
                e = {"name": n, "matching_algorithm": 6, "match": ""}
                ids[field, n] = s.call("POST", f"/api/{kind}/", e)["id"]

        def fields(d):
            f = {"tags": [ids["tags", t] for t in d.get("tags", [])]}
            for a, b in [("correspondent", "correspondent"), ("type", "document_type")]:
                if d.get(a):
                    f[b] = ids[a, d[a]]
            return f

        s.upload_all(known, fields)
        a, t = s.cpu(), time.time()
        s.call("POST", "/api/tasks/run/", {"task_type": "train_classifier"})
        r = {"filed": len(known), "new": len(asked), "learn_cpu_s": s.cpu() - a, "learn_s": time.time() - t}
        a = s.cpu()
        s.upload_all(asked, lambda d: {})
        r["new_cpu_ms_each"] = (s.cpu() - a) / len(asked) * 1000
        r["peak_mb"] = s.peak()
        got, url = {}, "/api/documents/?page_size=1000&page="
        for page in range(1, 100):
            j = s.call("GET", f"{url}{page}")
            got |= {d["title"]: d for d in j["results"]}
            if not j["next"]:
                break
        n = collections.Counter()
        for d in asked:
            g = got[d["title"]]
            for field, key in [("correspondent", "correspondent"), ("type", "document_type")]:
                if d.get(field):
                    want = ids.get((field, d[field]))
                    if want is None:
                        n[f"{field}_new"] += 1
                        n[f"{field}_new_wrong"] += g[key] is not None
                    else:
                        n[f"{field}_known"] += 1
                        n[f"{field}_right"] += g[key] == want
                        n[f"{field}_wrong"] += g[key] not in (None, want)
                        if field == "type" and g[key] is None:
                            n["type_offered"] += want in s.call("GET", f"/api/documents/{g['id']}/suggestions/")["document_types"]
            if "tags" in d:
                want = {ids["tags", t] for t in d["tags"] if ("tags", t) in ids}
                have = set(g["tags"])
                n["tags_right"] += len(want & have)
                n["tags_wrong"] += len(have - want)
                n["tags_missed"] += len(want - have)
            if d.get("date"):
                n["date_known"] += 1
                n["date_right"] += g["created"][:10] == d["date"]
        return r | n
    finally:
        s.close()


def say(name, r):
    l = []
    for f in ("correspondent", "type"):
        if k := r.get(f"{f}_known"):
            offered = f", {r['type_offered'] / k:.1%} suggested on the page" if f == "type" else ""
            l.append(f"{f}: {r[f'{f}_right'] / k:.1%} right, {r[f'{f}_wrong'] / k:.1%} wrong{offered}, of {k}")
        if k := r.get(f"{f}_new"):
            l.append(f"{f} nobody has made yet: {r[f'{f}_new_wrong'] / k:.1%} wrong of {k}")
    if "tags_right" in r:
        a, b, c = r["tags_right"], r["tags_wrong"], r["tags_missed"]
        l.append(f"tags: {a / max(a + b, 1):.1%} of those given are right, {a / (a + c):.1%} found, F1 {2 * a / (2 * a + b + c):.3f}")
    if k := r.get("date_known"):
        l.append(f"date: {r['date_right'] / k:.1%} right of {k}")
    l.append(f"learning {r['learn_cpu_s']:.2f} s CPU, a new document {r['new_cpu_ms_each']:.1f} ms CPU, at most {r['peak_mb']} MB")
    print(f"  {name:10} " + ("\n" + " " * 13).join(l), flush=True)


def main():
    a = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    a.add_argument("programs", nargs="+", metavar="NAME=PROGRAM")
    a.add_argument("--part", choices=["dev", "test"], default="test")
    a.add_argument("--only", default="")
    a.add_argument("--json")
    o = a.parse_args()
    out = {}
    for title, (load, filed, new) in RUNS.items():
        if o.only and title.split(",")[0] not in o.only.split(","):
            continue
        docs = load()
        print(title, flush=True)
        for p in o.programs:
            name, _, path = p.rpartition("=")
            r = run(os.path.abspath(path), docs, filed, new, o.part)
            say(name or "whitepaper", r)
            out.setdefault(title, {})[name or "whitepaper"] = r
    if o.json:
        with open(o.json, "w") as f:
            json.dump(out, f, indent=1)


if __name__ == "__main__":
    main()
