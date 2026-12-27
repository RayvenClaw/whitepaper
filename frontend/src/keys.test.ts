import { describe, expect, it } from "vitest";
import { GO, HELP, nameOfKey, shown } from "./keys";
import { MENU, SETTINGS } from "./menu";

const press = (key: string, more: Partial<KeyboardEvent> = {}) =>
  nameOfKey({ key, ctrlKey: false, metaKey: false, altKey: false, ...more });

describe("keys", () => {
  it("are named the same on every keyboard", () => {
    expect(press("K", { ctrlKey: true })).toBe("mod+k");
    expect(press("k", { metaKey: true })).toBe("mod+k");
    expect(press("?")).toBe("?");
    expect(press("Enter")).toBe("Enter");
    expect(press("k", { altKey: true })).toBe("alt+k");
    // AltGr+Q writes an @ on a German keyboard
    expect(press("@", { ctrlKey: true, altKey: true })).toBe("@");
  });

  it("are shown as they are printed", () => {
    expect(shown("g d")).toEqual(["G", "D"]);
    expect(shown("mod+k").at(-1)).toBe("K");
  });

  it("lead to pages that exist, each key once", () => {
    const pages = [...MENU.flatMap((g) => g.entries), SETTINGS].map((e) => e.href);
    for (const [, href] of GO) expect(pages).toContain(href);
    for (const [, keys] of HELP) expect(new Set(keys.map(([k]) => k)).size).toBe(keys.length);
  });
});
