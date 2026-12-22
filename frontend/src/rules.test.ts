import { describe, expect, it } from "vitest";
import { fromRules, toRules, viewHref } from "./rules";

const empty = { query: "", tag: "", correspondent: "", type: "", storage: "", inbox: "" };

describe("saved-view filter rules", () => {
  it("writes only the filters that are set, with paperless-ngx rule types", () => {
    expect(toRules(empty)).toEqual([]);
    expect(
      toRules({ ...empty, query: "rechnung", tag: "3", correspondent: "5", type: "7", storage: "9", inbox: "true" }),
    ).toEqual([
      { rule_type: 20, value: "rechnung" },
      { rule_type: 6, value: "3" },
      { rule_type: 3, value: "5" },
      { rule_type: 4, value: "7" },
      { rule_type: 25, value: "9" },
      { rule_type: 5, value: "true" },
    ]);
  });

  it("round-trips what it writes", () => {
    const f = { query: "x", tag: "1", correspondent: "2", type: "3", storage: "4", inbox: "true" };
    expect(fromRules(toRules(f))).toEqual(f);
  });

  it("links a saved view to its filters", () => {
    const filter_rules = [{ rule_type: 6, value: "1" }];
    expect(viewHref({ filter_rules, sort_field: "created", sort_reverse: true })).toBe(
      "/documents?tag=1&ordering=-created",
    );
    expect(viewHref({ filter_rules, sort_field: null, sort_reverse: true })).toBe("/documents?tag=1");
  });

  it("reads rules written by other clients", () => {
    expect(fromRules([{ rule_type: 19, value: "title" }])).toEqual({ ...empty, query: "title" });
    expect(
      fromRules([
        { rule_type: 6, value: "1" },
        { rule_type: 6, value: "2" },
      ]).tag,
    ).toBe("1");
    expect(fromRules([{ rule_type: 20, value: null }]).query).toBe("");
    expect(fromRules([{ rule_type: 99, value: "?" }])).toEqual(empty);
  });
});
