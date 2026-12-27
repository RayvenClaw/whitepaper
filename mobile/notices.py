#!/usr/bin/env python3
"""The notices that have to go along with the program: which works of others are in it, and their licences.

Almost all of these licences allow anything as long as their text and the names of the authors stay with the program. This
collects them from the sources cargo has fetched, for the app (build-apk.sh) and for the server (Dockerfile):

    python3 notices.py --package NAME --target TRIPLE [--also TITLE=FILE_OR_DIRECTORY]... [--npm DIRECTORY] >notices.txt

Runs in the directory of the workspace. Only what ends up in the program counts: neither tools nor what is used in tests.
It fails if a crate has no licence text that could be shown, so that none is left out unnoticed.

In front it says where the source code of all that is, as the GPL wants: for PDFium and Skia, which come compiled, too. A
DIRECTORY has to hold the `revinfo.json` of PDFium's archive for that, which names the revisions it was built from.
"""

import argparse
import json
import re
import subprocess
import sys
from pathlib import Path

NAMED = re.compile(r"(licen[cs]e|copying|copyright|notice|unlicense|authors)([-_.].*)?$", re.I)
CODE = {".rs", ".py", ".c", ".h", ".go", ".js", ".html", ".toml", ".json"}
# whoever offers a choice is taken at the first of these; all of them may be part of a work under GPL-3.0-only
LIKED = ["MIT", "ISC", "Zlib", "BSD-3-Clause", "BSD-2-Clause", "Apache-2.0"]

MIT = """Permission is hereby granted, free of charge, to any person obtaining a copy of this software and associated documentation files (the "Software"), to deal in the Software without restriction, including without limitation the rights to use, copy, modify, merge, publish, distribute, sublicense, and/or sell copies of the Software, and to permit persons to whom the Software is furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE SOFTWARE."""


def cargo(*args):
    return subprocess.run(["cargo", *args], check=True, stdout=subprocess.PIPE, text=True).stdout


def read(path):
    text = path.read_text(encoding="utf-8", errors="replace").replace("\r\n", "\n").replace("\f", "\n")
    return "\n".join(line.rstrip() for line in text.split("\n")).strip()


def files(root):
    """Licence files of a package, also those of foreign code in it, but not what its tests lie on."""
    found = []
    for path in sorted(root.rglob("*")):
        parts = path.relative_to(root).parts
        if len(parts) > 4 or any(p in ("tests", "test", "examples", "benches", "fuzz", "docs", "node_modules") for p in parts[:-1]):
            continue
        folder = len(parts) > 1 and parts[-2].lower() in ("licenses", "licences")
        if path.is_file() and path.suffix.lower() not in CODE and (folder or NAMED.match(parts[-1])):
            found.append(path)
    return found


def is_for(path, licence):
    """Whether a file is about another licence than the one taken."""
    name = path.name.lower()
    about = {
        "MIT": "mit", "Apache-2.0": "apache", "BSD-3-Clause": "bsd", "BSD-2-Clause": "bsd", "ISC": "isc", "Zlib": "zlib",
        "Unlicense": "unlicense", "0BSD": "0bsd", "BSL-1.0": "boost", "GPL-2.0-only": "gpl",
    }  # fmt: skip
    others = [word for key, word in about.items() if key != licence and word != about.get(licence)]
    return about.get(licence, "?") in name or not any(word in name for word in others)


def taken(expression):
    """The licence taken where there is a choice; `None` if everything it says applies."""
    choice = expression.replace("/", " OR ")
    if " OR " not in choice or " AND " in choice or "(" in choice:
        return None
    options = [o.strip() for o in choice.split(" OR ")]
    return next((o for o in LIKED if o in options), options[0])


def crates(package, target):
    known = {(p["name"], p["version"]): p for p in json.loads(cargo("metadata", "--locked", "--format-version", "1"))["packages"]}
    tree = cargo("tree", "--locked", "--package", package, "--target", target, "-e", "normal,no-proc-macro", "--prefix", "none", "-f", "{p}")
    for name, version in sorted({tuple(line.split()[:2]) for line in tree.splitlines() if line.strip()}):
        p = known[(name, version.lstrip("v"))]
        if p["source"] is None:
            continue  # our own
        yield p


def pdfium_sources(revinfo):
    """What PDFium was built from. Entries without a revision are tools that were fetched compiled."""
    parts = json.loads(revinfo.read_text())
    return "\n".join(f"{path}\n    {p['url']} {p['rev']}" for path, p in parts.items() if p["rev"])


def main():
    a = argparse.ArgumentParser()
    a.add_argument("--package", required=True)
    a.add_argument("--target", required=True)
    a.add_argument("--also", action="append", default=[])
    a.add_argument("--npm")
    a = a.parse_args()

    # text -> who is under it
    texts, missing = {}, []
    sources = [
        "Rust crates, named below with their versions: https://crates.io/crates/NAME/VERSION",
    ]
    by_repo = {}  # (repository, licence) -> the texts of a crate from there

    def add(who, text):
        key = re.sub(r"\W+", " ", text).lower()
        texts.setdefault(key, (text, []))[1].append(who)

    for p in crates(a.package, a.target):
        root, licence = Path(p["manifest_path"]).parent, p["license"] or ""
        who, one = f"{p['name']} {p['version']}", taken(licence)
        if p["name"] == "skia-bindings":
            tag = p["metadata"]["skia"]
            sources.append(
                f"Skia: https://github.com/rust-skia/skia/tree/{tag} (its file DEPS names the revisions of what is built into it), "
                f"built by https://github.com/rust-skia/rust-skia/tree/{p['version']}"
            )
        if "GPL-3.0-only" in licence:
            add(who, "Used under the GNU General Public License, version 3, as this program itself: https://slint.dev")
            continue
        found = [f for f in files(root) if one is None or is_for(f, one)]
        for f in found:
            add(who, read(f))
        if found:
            by_repo.setdefault((p["repository"], licence), [read(f) for f in found])
        if not found:
            authors = ", ".join(re.sub(r"\s*<[^>]*>", "", n) for n in p["authors"]) or f"The authors of {p['name']}"
            where = p["repository"] or f"https://crates.io/crates/{p['name']}"
            if one == "MIT" or licence == "MIT":
                add(who, f"Copyright (c) {authors}\n{where}\n\n{MIT}")
            elif one == "Apache-2.0" or licence.startswith("Apache-2.0"):
                add(who, f"Copyright {authors}\n{where}\n\nLicensed under the Apache License, Version 2.0; its text stands elsewhere in this list.")
            else:
                missing.append((who, p["repository"], licence))
    # crates from one repository often have the text beside them, where only one of them brings it along
    for who, repo, licence in missing:
        for text in by_repo.get((repo, licence), []):
            add(who, text)
    missing = [f"{who} ({licence})" for who, repo, licence in missing if not repo or (repo, licence) not in by_repo]

    if a.npm:
        sources.append("npm packages, named below with their versions: https://www.npmjs.com/package/NAME/v/VERSION")
        lock = json.loads((Path(a.npm) / "package-lock.json").read_text())["packages"]
        for path, p in lock.items():
            if path and not p.get("dev"):
                name = path.removeprefix("node_modules/")
                found = files(Path(a.npm) / path)
                for f in found:
                    add(f"{name} {p['version']}", read(f))
                if not found:
                    missing.append(name)

    for also in a.also:
        title, path = also.split("=", 1)
        path = Path(path)
        if path.is_dir():
            sources.append(
                f"{title}: these repositories at these revisions, built by https://github.com/bblanchon/pdfium-binaries\n"
                + pdfium_sources(path / "revinfo.json")
            )
        for f in sorted(path.iterdir()) if path.is_dir() else [path]:
            # 2.5 MB about the Rust library, which is in here anyway and named below
            if f.suffix not in (".html", ".json"):
                add(title if f == path or f.stem.lower() == title.lower() else f"{title}: {f.stem}", read(f))
    add("The Rust standard library", f"Copyright (c) The Rust Project Developers\nhttps://www.rust-lang.org\n\n{MIT}")

    if missing:
        sys.exit("no licence text for: " + ", ".join(missing))
    out = ["This program contains works of others. These are their notices and licences."]
    out.append("Where their source code is\n\n" + "\n\n".join(sources))
    for text, who in sorted(texts.values(), key=lambda t: t[1][0].lower()):
        out.append("=" * 40 + "\n" + ", ".join(dict.fromkeys(who)) + "\n\n" + text)
    print("\n\n".join(out))


main()
