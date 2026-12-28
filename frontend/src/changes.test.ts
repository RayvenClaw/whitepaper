import { describe, expect, it } from "vitest";
import { changes, rebase } from "./changes";

describe("changes", () => {
  it("has only what is different", () => {
    const was = { title: "a", correspondent: 1, tags: [2, 1], archive_serial_number: null };
    expect(changes(was, { ...was })).toEqual({});
    expect(changes(was, { ...was, tags: [1, 2] })).toEqual({});
    expect(changes(was, { ...was, title: "b", correspondent: null as unknown as number })).toEqual({
      title: "b",
      correspondent: null,
    });
    expect(changes(was, { ...was, tags: [1] })).toEqual({ tags: [1] });
  });
});

describe("rebase", () => {
  it("leaves alone what somebody else changed meanwhile", () => {
    const was = { title: "a", correspondent: 1, tags: [1, 2] };
    expect(rebase(was, { ...was, title: "b" }, { title: "a", correspondent: 7, tags: [1, 2, 3] })).toEqual({
      title: "b",
    });
  });

  it("adds and takes away tags instead of setting them all", () => {
    const now = { tags: [2, 4] };
    expect(rebase({ tags: [1, 2] }, now, { tags: [1, 2, 3] }).tags).toEqual([2, 3, 4]);
    // the other one took 2 away, and added 4 as well
    expect(rebase({ tags: [1, 2] }, now, { tags: [1, 4] }).tags).toEqual([4]);
  });

  it("does the same with custom fields", () => {
    const was = [
      { field: 1, value: "a" },
      { field: 2, value: "b" },
      { field: 3, value: null },
    ];
    const now = [
      { field: 1, value: "mine" },
      { field: 3, value: null },
      { field: 4, value: "new" },
    ];
    const there = [
      { field: 1, value: "a" },
      { field: 2, value: "b" },
      { field: 3, value: "theirs" },
      { field: 5, value: "x" },
    ];
    expect(rebase({ custom_fields: was }, { custom_fields: now }, { custom_fields: there }).custom_fields).toEqual([
      { field: 1, value: "mine" },
      { field: 3, value: "theirs" },
      { field: 5, value: "x" },
      { field: 4, value: "new" },
    ]);
  });
});
