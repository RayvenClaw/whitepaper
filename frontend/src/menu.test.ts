import { afterEach, describe, expect, it } from "vitest";
import type { SavedView } from "./api";
import { activeKey, groups, menuViews, startHref } from "./menu";
import { viewHref } from "./rules";
import { me, savedViews } from "./session";

const signIn = (permissions: string[], whitepaper = {}, is_superuser = false) => {
  me.value = {
    user: { id: 1, username: "eva", is_superuser, is_staff: false, groups: [] },
    permissions,
    settings: { whitepaper },
  };
};
const view = (id: number, name: string): SavedView => ({
  id,
  name,
  sort_field: "created",
  sort_reverse: true,
  filter_rules: [{ rule_type: 6, value: String(id) }],
  user_can_change: true,
  owner: 1,
});
const keys = () => groups().flatMap((g) => g.entries.map((e) => e.key));

afterEach(() => {
  me.value = null;
  savedViews.value = [];
});

describe("menu", () => {
  it("offers what the account may use", () => {
    signIn(["view_document"]);
    expect(keys()).toEqual(["dashboard", "documents", "inbox", "manage", "emergency", "trash"]);
    signIn([], {}, true);
    expect(keys()).toContain("backup");
  });
  it("is in the chosen order, group by group", () => {
    signIn(["view_document"], { menuOrder: ["trash", "manage", "inbox", "dashboard"] });
    expect(keys()).toEqual(["inbox", "dashboard", "documents", "trash", "manage", "emergency"]);
  });
  it("knows where one is", () => {
    savedViews.value = [view(3, "Tax")];
    signIn(["view_document"]);
    expect(activeKey("/documents/12")).toBe("documents");
    expect(activeKey("/documents?inbox=true&ordering=-added")).toBe("inbox");
    expect(activeKey("/upload/scan")).toBe("scan");
    expect(activeKey("/upload/import")).toBe("upload");
    expect(activeKey("/settings/list")).toBe("settings");
    expect(activeKey(viewHref(savedViews.value[0]))).toBe("view:3");
    expect(activeKey(`${viewHref(savedViews.value[0])}&page=2`)).toBe("view:3");
  });
  it("starts where the user wants, if that is still there", () => {
    savedViews.value = [view(3, "Tax"), view(4, "Car")];
    signIn(["view_document"], { start: "view:3", hiddenViews: [4] });
    expect(startHref()).toBe(viewHref(savedViews.value[0]));
    expect(menuViews().map((v) => v.id)).toEqual([3]);
    signIn(["view_document"], { start: "view:9" });
    expect(startHref()).toBe("/dashboard");
    // no permission for it any more
    signIn(["view_document"], { start: "upload" });
    expect(startHref()).toBe("/dashboard");
  });
});
