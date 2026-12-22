import { describe, expect, it } from "vitest";
import { type Filters, fromRules, NO_FILTERS, toApi, toRules, viewHref } from "./rules";

const empty = NO_FILTERS;
const full: Filters = {
  query: "rechnung",
  tag: "3,4",
  notag: "8",
  correspondent: "5",
  type: "7",
  storage: "9",
  inbox: "true",
  from: "2026-01-01",
  to: "2026-12-31",
  cf: '[2,"gte",10]',
  extra: '[[13,"2026-05-01"]]',
};

describe("saved-view filter rules", () => {
  it("writes only the filters that are set, with paperless-ngx rule types", () => {
    expect(toRules(empty)).toEqual([]);
    expect(toRules(full)).toEqual([
      { rule_type: 20, value: "rechnung" },
      { rule_type: 6, value: "3" },
      { rule_type: 6, value: "4" },
      { rule_type: 17, value: "8" },
      { rule_type: 3, value: "5" },
      { rule_type: 4, value: "7" },
      { rule_type: 25, value: "9" },
      { rule_type: 5, value: "true" },
      { rule_type: 44, value: "2026-01-01" },
      { rule_type: 43, value: "2026-12-31" },
      { rule_type: 42, value: '[2,"gte",10]' },
      { rule_type: 13, value: "2026-05-01" },
    ]);
  });

  it("round-trips what it writes", () => {
    expect(fromRules(toRules(full))).toEqual(full);
    const none = { ...empty, tag: "none", correspondent: "none", type: "none", storage: "none" };
    expect(fromRules(toRules(none))).toEqual(none);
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
    expect(fromRules([{ rule_type: 20, value: null }]).query).toBe("");
    // "one of" with one entry fits the form, with several it is kept as it is
    expect(fromRules([{ rule_type: 26, value: "4" }])).toEqual({ ...empty, correspondent: "4" });
    const several = fromRules([
      { rule_type: 26, value: "4" },
      { rule_type: 26, value: "5" },
    ]);
    expect(several).toEqual({ ...empty, extra: '[[26,"4"],[26,"5"]]' });
    expect(toApi(several)).toEqual({ correspondent__id__in: "4,5" });
    expect(toApi(fromRules([{ rule_type: 5, value: "false" }]))).toEqual({ is_in_inbox: "false" });
  });

  it("keeps rules it does not know but sends nothing for them", () => {
    const f = fromRules([{ rule_type: 99, value: "?" }]);
    expect(f).toEqual({ ...empty, extra: '[[99,"?"]]' });
    expect(toApi(f)).toEqual({});
  });
});

describe("document list parameters", () => {
  it("translates every filter", () => {
    expect(toApi(full)).toEqual({
      query: "rechnung",
      tags__id__all: "3,4",
      tags__id__none: "8",
      correspondent__id: "5",
      document_type__id: "7",
      storage_path__id: "9",
      is_in_inbox: "true",
      created__date__gte: "2026-01-01",
      created__date__lte: "2026-12-31",
      custom_field_query: '[2,"gte",10]',
      added__date__lt: "2026-05-01",
    });
    expect(toApi({ ...empty, tag: "none", correspondent: "none" })).toEqual({
      is_tagged: "false",
      correspondent__isnull: "true",
    });
  });

  it("combines two custom field conditions", () => {
    const extra = JSON.stringify([[42, '["OR",[[1,"exists",true]]]']]);
    expect(JSON.parse(toApi({ ...empty, cf: '[2,"exact",1]', extra }).custom_field_query)).toEqual([
      "AND",
      [
        [2, "exact", 1],
        ["OR", [[1, "exists", true]]],
      ],
    ]);
  });
});
