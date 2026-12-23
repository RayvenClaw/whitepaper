import { describe, expect, it } from "vitest";
import { pdfName, readNote } from "./notes";

describe("notes from other apps", () => {
  it("takes title, boxes and day from Google Keep", () => {
    const keep = {
      title: "Shopping",
      isTrashed: false,
      userEditedTimestampUsec: 1_780_000_000_000_000,
      listContent: [
        { text: "milk", isChecked: true },
        { text: "bread", isChecked: false },
      ],
    };
    const n = readNote("x.json", JSON.stringify(keep));
    expect(n?.title).toBe("Shopping");
    expect(n?.text).toBe("- [x] milk\n- [ ] bread\n");
    expect(n?.day).toMatch(/^2026-05-2/);
    expect(readNote("x.json", JSON.stringify({ title: "x", isTrashed: true }))).toBeNull();
    expect(() => readNote("x.json", "{}")).toThrow(/Google Keep/);
  });
  it("uses the first heading or the file's name as title", () => {
    expect(readNote("a.md", "# Plan\n\none")).toEqual({ title: "Plan", text: "one", day: "" });
    expect(readNote("My list.txt", "one")).toEqual({ title: "My list", text: "one", day: "" });
  });
  it("makes file names every system takes", () => {
    expect(pdfName('a/b: "c"', "Memo")).toBe("a b c.pdf");
    expect(pdfName("  ", "Memo")).toBe("Memo.pdf");
  });
});
