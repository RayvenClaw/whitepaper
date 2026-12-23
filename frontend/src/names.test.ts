import { describe, expect, it } from "vitest";
import { has, shortlist } from "./names";

describe("has", () => {
  it("finds names whatever the case and the accents", () => {
    expect(has("Österreichische Post", "osterr")).toBe(true);
    expect(has("Strasse", "Straße ")).toBe(true);
    expect(has("cafe", "CAFÉ")).toBe(true);
    expect(has("Bank", "tax")).toBe(false);
    expect(has("Bank", " ")).toBe(true);
  });
});

describe("shortlist", () => {
  const tag = (id: number, name: string, document_count: number) => ({ id, name, document_count });
  const all = [tag(1, "bank", 1), tag(2, "car", 9), tag(3, "carpet", 0), tag(4, "tax", 5)];
  it("shows the most used, in the order of the list", () => {
    const { shown, more } = shortlist(all, "", 2);
    expect(shown.map((t) => t.name)).toEqual(["car", "tax"]);
    expect(more).toBe(2);
    expect(shortlist(all, "", 4)).toEqual({ shown: all, more: 0 });
  });
  it("shows what fits, also what is hardly used", () => {
    expect(shortlist(all, "car", 2)).toEqual({ shown: [all[1], all[2]], more: 0 });
    expect(shortlist(all, "a", 2)).toEqual({ shown: [all[0], all[1]], more: 2 });
    expect(shortlist(all, "zebra", 2)).toEqual({ shown: [], more: 0 });
  });
});
