import { describe, expect, it } from "vitest";
import { best, rank, unfinished } from "./find";

describe("the quick finder", () => {
  it("finds names the way people type them", () => {
    expect(rank("Finanzamt Österreich", "osterr")).toBe(2);
    expect(rank("Hauptstraße 5", "hauptstrasse")).toBe(1);
    expect(rank("Donau Schutz Versicherung", "vers don")).toBe(2);
    expect(rank("Donau Schutz Versicherung", "sicher")).toBe(3);
    expect(rank("Donau Schutz Versicherung", "donau bank")).toBeNull();
    expect(rank("Rechnung", "")).toBeNull();
  });

  it("puts the best first, and the more used of two that fit as well", () => {
    const list = [
      { name: "Meine Bank", document_count: 90 },
      { name: "Bankhaus Nord", document_count: 2 },
      { name: "Bankhaus Süd", document_count: 7 },
      { name: "Bank", document_count: 0 },
      { name: "Strom", document_count: 99 },
    ];
    expect(best(list, "bank", 3).map((x) => x.name)).toEqual(["Bank", "Bankhaus Süd", "Bankhaus Nord"]);
  });

  it("takes the last word for the beginning of one", () => {
    expect(unfinished("rechnung stro")).toBe("rechnung stro*");
    for (const q of ['"exact words"', "title:tax", "inv*"]) expect(unfinished(q)).toBe(q);
  });
});
