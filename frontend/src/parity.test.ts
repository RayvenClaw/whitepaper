// The rule of this project: everything that works in the web UI has to work in the mobile app and be possible to do from
// there (openspec/project.md). A new request, page, setting, column or filter here without its counterpart in the app
// makes this fail. The way out is to build it in the app (mobile/), not to add an excuse: mobile/parity.json says what
// belongs there.
import { describe, expect, it } from "vitest";
import { CF_TYPES } from "./cf";
import { MENU } from "./menu";
import { COLUMNS, DEFAULTS, SECTIONS } from "./prefs";
import { LOOKS } from "./quad";
import { describeRule, NO_FILTERS, toApi } from "./rules";

/** The sources without comments: naming an address in one is not asking for it. */
const raw = (l: Record<string, unknown>) =>
  (Object.entries(l) as [string, string][]).map(([f, t]): [string, string] => [
    f,
    t.replace(/\/\*[\s\S]*?\*\//g, "").replace(/^\s*\/\/.*$/gm, ""),
  ]);
const web = raw(
  import.meta.glob(["./**/*.{ts,tsx}", "!./**/*.test.ts"], { query: "?raw", import: "default", eager: true }),
);
const app = raw(
  import.meta.glob(["../../mobile/{app,core}/src/**/*.rs", "../../mobile/app/ui/*.slint"], {
    query: "?raw",
    import: "default",
    eager: true,
  }),
);
interface Parity {
  features: Record<string, Record<string, string[]>>;
  requests: Record<string, string>;
  browser: Record<string, string>;
}
// not imported: the image is built from this folder alone, where there is no app to compare with
const parity: Parity = JSON.parse(
  Object.values(
    import.meta.glob("../../mobile/parity.json", { query: "?raw", import: "default", eager: true }),
  )[0] as string,
);
/** Tests at the end of a Rust file prove nothing about the app. */
const code = app.map(([f, t]) => [f, t.split("#[cfg(test)]\nmod tests")[0] ?? ""] as [string, string]);
const all = code.map(([, t]) => t).join("\n");
const file = (l: [string, string][], end: string) => l.find(([f]) => f.endsWith(end))?.[1] ?? "";

/** The index after the bracket that closes the one at `at`; quotes are not looked at. */
function closing(t: string, at: number, open: string, close: string): number {
  let deep = 0;
  for (let i = at; i < t.length; i++) {
    if (t[i] === open) deep++;
    else if (t[i] === close && --deep === 0) return i + 1;
  }
  return t.length;
}

/** `/api/documents/${id}/notes/?id=…` or `/api/documents/{id}/notes/` → `/api/documents/{}/notes/` */
function address(t: string, at: number, mark: "${" | "{"): string {
  let out = "";
  for (let i = at; i < t.length; ) {
    if (t.startsWith(mark, i)) {
      i = closing(t, i + mark.length - 1, "{", "}");
      // what stands after the last slash is a query
      out += "{}";
    } else if (/[\w/-]/.test(t[i] as string)) out += t[i++];
    else break;
  }
  return out.replace(/[^/]*$/, "");
}

const LABELS = ["tags", "correspondents", "document_types", "storage_paths"];
const LISTS = [...LABELS, "custom_fields", "saved_views"];
/** Addresses with a changing part that stands for a few fixed words. */
const EITHER: Record<string, string[]> = {
  "/api/{}/": LISTS.map((k) => `/api/${k}/`),
  "/api/{}/{}/": LABELS.map((k) => `/api/${k}/{}/`),
  "/api/documents/{}/{}/": ["/api/documents/{}/preview/", "/api/documents/{}/thumb/"],
  "/api/compose/{}/": ["/api/compose/memo/", "/api/compose/letter/"],
};

interface Request {
  /** `*`: it does not show in the text. */
  method: string;
  path: string;
  where: string;
}

/** Where an address of the API begins; the app may have the server's own in front. */
const ADDRESS = /["'`](?:\{\})?\/api\//g;

/** Every address of the API in the text, with the call it stands in. */
function requests(
  sources: [string, string][],
  mark: "${" | "{",
  method: (call: string, args: string, nth: number, of: number) => string,
): Request[] {
  const out: Request[] = [];
  for (const [f, t] of sources) {
    // the brackets that are open at each address
    const opened: number[] = [];
    let last = 0;
    each: for (const m of t.matchAll(ADDRESS)) {
      for (; last < m.index; last++) {
        if (t[last] === "(") opened.push(last);
        else if (t[last] === ")") opened.pop();
      }
      const path = address(t, t.indexOf("/api/", m.index), mark);
      let found = "*";
      // the nearest call that says how it asks
      for (let i = opened.length - 1; i >= 0 && found === "*"; i--) {
        const at = opened[i] as number;
        const args = t.slice(at, closing(t, at, "(", ")"));
        const name = t.slice(Math.max(0, at - 160), at).match(/(\w+)(?:<[^()]*>)?$/)?.[1] ?? "";
        if (name === "startsWith") continue each;
        const here = [...args.matchAll(ADDRESS)].map((x) => at + x.index);
        found = method(name, args, here.indexOf(m.index), here.length);
      }
      for (const p of EITHER[path] ?? [path]) out.push({ method: found, path: p, where: f });
    }
  }
  return out;
}

const asked = requests(web, "${", (call, args, nth, of) => {
  if (!["api", "apiFetch", "download", "blobUrl"].includes(call)) return "*";
  // `method: edit.id ? "PATCH" : "POST"` goes with two addresses in the same order
  const said = args.match(/method:\s*(?:[^,"}]*\?\s*)?"([A-Z]+)"(?:\s*:\s*"([A-Z]+)")?/);
  if (!said) return "GET";
  return (of > 1 && nth === 1 ? said[2] : undefined) ?? (said[1] as string);
});
const done = requests(code, "{", (call, args) => {
  if (call === "call") return args.match(/^\(\s*"([A-Z]+)"/)?.[1] ?? "*";
  const known: Record<string, string> = { get: "GET", bytes: "GET", post: "POST", patch: "PATCH", put_part: "PUT" };
  return known[call] ?? "*";
});

const excused = Object.keys(parity.requests);
const fits = (r: Request, l: Request[]) =>
  l.some((x) => x.path === r.path && (x.method === r.method || x.method === "*" || r.method === "*"));

/** What the web UI has, by kind; each has to be in parity.json. */
const texts = (t: string, r: RegExp) => [...new Set([...t.matchAll(r)].map((m) => m[1] as string))];
const { appearance, ...choices } = DEFAULTS;
const offered: Record<string, string[]> = {
  page: texts(file(web, "/main.tsx"), /(\w+): \(\) => import\("\.\/views\//g),
  menu: MENU.flatMap((g) => g.entries).map((e) => e.key),
  "settings page": texts(file(web, "/views/Settings.tsx"), /\["(\w+)", "[^"]+", \w+Page/g),
  // the only one without a value in the beginning
  choice: [...Object.keys(choices), "columns", ...Object.keys(appearance).map((k) => `appearance.${k}`)],
  "part of the dashboard": SECTIONS.map(([k]) => k),
  column: COLUMNS.map(([k]) => k),
  "part of a document's page": texts(
    file(web, "/views/settings/look.tsx").match(/const PANELS[^;]*;/)?.[0] ?? "",
    /\["(\w+)"/g,
  ),
  filter: Object.keys(NO_FILTERS),
  "change to several documents": [...new Set(web.flatMap(([, t]) => texts(t, /(?:bulk\(|method: )"([a-z_]+)"/g)))],
};
const { features, browser } = parity;

const HOW =
  "Everything that works in the web UI has to work in the mobile app, too. Build it in mobile/, and name it in mobile/parity.json";

describe("the mobile app can do what the web UI can", () => {
  it("reads both sources", () => {
    // so that a moved folder does not make everything below pass
    expect(asked.length).toBeGreaterThan(90);
    expect(done.length).toBeGreaterThan(80);
    expect(asked).toContainEqual({ method: "PATCH", path: "/api/users/{}/", where: "./views/Admin.tsx" });
    expect(asked).toContainEqual({ method: "POST", path: "/api/users/", where: "./views/Admin.tsx" });
    for (const [kind, l] of Object.entries(offered)) expect(l.length, kind).toBeGreaterThan(3);
  });

  it("asks the server for the same things", () => {
    const missing = asked
      .filter((r) => !fits(r, done) && !excused.some((e) => e === `${r.method} ${r.path}` || e === `* ${r.path}`))
      .map((r) => `${r.method} ${r.path} (${r.where})`);
    expect([...new Set(missing)], HOW).toEqual([]);
  });

  it.each(Object.keys(offered))("has every %s", (kind) => {
    const missing = (offered[kind] ?? []).filter((k) => !features[kind]?.[k] && !browser[`${kind}: ${k}`]);
    expect(missing, HOW).toEqual([]);
  });

  it("has what parity.json says it has", () => {
    const wrong = Object.entries(features).flatMap(([kind, l]) =>
      Object.entries(l).flatMap(([k, marks]) =>
        marks.length ? marks.filter((m) => !all.includes(m)).map((m) => `${kind}: ${k}: ${m}`) : [`${kind}: ${k}`],
      ),
    );
    expect(wrong, "This is no longer in the app's sources").toEqual([]);
  });

  it("knows the same kinds of fields, looks, orders and rules of views", () => {
    const has = (l: string[], where: string) => l.filter((k) => !file(code, where).includes(`"${k}"`));
    expect(has(Object.keys(CF_TYPES), "/ctl/manage.rs"), HOW).toEqual([]);
    expect(
      has(
        LOOKS.map(([k]) => k),
        "/ctl/papers.rs",
      ),
      HOW,
    ).toEqual([]);
    const orders = COLUMNS.flatMap(([, , by]) => by ?? []);
    expect(has(orders, "/core/src/store.rs"), HOW).toEqual([]);
    const rules = Array.from({ length: 100 }, (_, n) => n).filter((n) => describeRule(n));
    const params = rules.map((n) => Object.keys(toApi({ ...NO_FILTERS, extra: JSON.stringify([[n, "1"]]) }))[0]);
    const known = texts(file(code, "/core/src/views.rs").match(/const RULES[^;]*;[^;]*;/)?.[0] ?? "", /"(\w+)"/g);
    expect(known, HOW).toEqual(params);
  });

  it("makes no excuse that is not needed", () => {
    const stale = [
      ...excused.filter((e) => {
        const [method, path] = e.split(" ");
        return (
          !asked.some((r) => r.path === path && (method === "*" || r.method === method)) || all.includes(`"${path}"`)
        );
      }),
      ...Object.keys(browser).filter((b) => {
        const [kind, k] = b.split(": ") as [string, string];
        return !offered[kind]?.includes(k) || !!features[kind]?.[k];
      }),
      ...Object.entries(features).flatMap(([kind, l]) =>
        Object.keys(l)
          .filter((k) => !offered[kind]?.includes(k))
          .map((k) => `${kind}: ${k}`),
      ),
    ];
    expect(stale, "Remove this from mobile/parity.json").toEqual([]);
    for (const why of [...Object.values(parity.requests), ...Object.values(browser)])
      expect(why.length).toBeGreaterThan(20);
  });
});
