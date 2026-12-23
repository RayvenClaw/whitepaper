import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";
import { arrange, columnsOf, DEFAULTS, prefs, setPrefs } from "./prefs";
import { type Me, me } from "./session";

const account = (settings: Record<string, unknown>): Me => ({
  user: { id: 1, username: "eva", is_superuser: true, is_staff: true, groups: [] },
  permissions: [],
  settings,
});

describe("arrange", () => {
  it("keeps the chosen order and drops what is gone", () => {
    expect(arrange(["a", "b", "c"], ["c", "x", "a", "b"])).toEqual(["c", "a", "b"]);
    expect(arrange(["a", "b"], ["b", "b", "a"])).toEqual(["b", "a"]);
  });
  it("puts what is new after its neighbour", () => {
    expect(arrange(["a", "b", "c", "d"], ["d", "a", "c"])).toEqual(["d", "a", "b", "c"]);
    expect(arrange(["new", "a", "b"], ["b", "a"])).toEqual(["new", "b", "a"]);
    expect(arrange([1, 2, 3], [])).toEqual([1, 2, 3]);
  });
});

describe("columnsOf", () => {
  it("understands what older versions stored", () => {
    expect(columnsOf({ hiddenColumns: ["preview", "tags"] })).toEqual(["title", "correspondent", "type", "created"]);
  });
  it("always has the title", () => {
    expect(columnsOf({ hiddenColumns: [], columns: ["asn", "cf:3"] })).toEqual(["title", "asn", "cf:3"]);
    expect(columnsOf({ hiddenColumns: ["tags"], columns: ["created", "title"] })).toEqual(["created", "title"]);
  });
});

describe("setPrefs", () => {
  let server: Record<string, unknown>;
  let refuse = false;
  beforeEach(() => {
    refuse = false;
    vi.stubGlobal("fetch", async (_: string, init: RequestInit) => {
      if (init.method !== "POST") return Response.json(account(structuredClone(server)));
      if (refuse) return Response.json({ detail: "No." }, { status: 403 });
      server = JSON.parse(String(init.body)).settings;
      return Response.json({ success: true });
    });
  });
  afterEach(() => {
    vi.unstubAllGlobals();
    me.value = null;
  });

  it("keeps what another tab changed meanwhile, and what other apps store", async () => {
    server = { language: "de", whitepaper: { cards: 4 } };
    me.value = account({ whitepaper: {} });
    await Promise.all([setPrefs({ byUse: true }), setPrefs({ pageSize: 50 })]);
    expect(server).toEqual({ language: "de", whitepaper: { cards: 4, byUse: true, pageSize: 50 } });
  });
  it("sends a change that is still on its way when the page is closed, and only then", async () => {
    server = {};
    me.value = account({ whitepaper: {} });
    const sent: RequestInit[] = [];
    const real = fetch;
    vi.stubGlobal("fetch", (url: string, init: RequestInit) => {
      if (init.keepalive) sent.push(init);
      return real(url, init);
    });
    const done = setPrefs({ listView: "cards" });
    dispatchEvent(new Event("pagehide"));
    await done;
    expect(sent.map((i) => JSON.parse(String(i.body)).settings.whitepaper)).toEqual([{ listView: "cards" }]);
    await new Promise((r) => setTimeout(r));
    dispatchEvent(new Event("pagehide"));
    expect(sent.length).toBe(1);
  });
  it("undefined goes back to the beginning", async () => {
    server = { whitepaper: { cards: 4 } };
    me.value = account({ whitepaper: { cards: 4 } });
    const done = setPrefs({ cards: undefined });
    expect(prefs().cards).toBe(DEFAULTS.cards);
    await done;
    expect(server).toEqual({ whitepaper: {} });
  });
  it("does not show as kept what the server refused", async () => {
    server = { whitepaper: { cards: 4 } };
    me.value = account({ whitepaper: { cards: 4 } });
    refuse = true;
    const done = setPrefs({ cards: 24 });
    expect(prefs().cards).toBe(24);
    await expect(done).rejects.toThrow("No.");
    expect(prefs().cards).toBe(4);
  });
  it("fills in choices of the appearance that are newer than what is stored", () => {
    me.value = account({ whitepaper: { appearance: { accent: "blue" } } });
    expect(prefs().appearance).toEqual({ ...DEFAULTS.appearance, accent: "blue" });
  });
});
