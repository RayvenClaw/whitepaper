import { beforeEach, expect, it, vi } from "vitest";
import { EMPTY, keepDraft, leaveDrafts, readDraft } from "./drafts";
import { type Me, me } from "./session";

const store = new Map<string, string>();
const user = (id: number) => {
  me.value = {
    user: { id, username: "x", is_superuser: false, is_staff: false, groups: [] },
    permissions: [],
    settings: {},
  } as Me;
};
beforeEach(() => {
  store.clear();
  vi.stubGlobal("localStorage", {
    getItem: (k: string) => store.get(k) ?? null,
    setItem: (k: string, v: string) => store.set(k, v),
    removeItem: (k: string) => store.delete(k),
  });
  user(1);
});

it("keeps a draft for the account that wrote it", () => {
  keepDraft("letter", { ...EMPTY, text: "Dear Ann", recipient: "Ann" });
  expect(readDraft("letter").text).toBe("Dear Ann");
  user(2);
  expect(readDraft("letter")).toEqual(EMPTY);
  user(1);
  expect(readDraft("letter").recipient).toBe("Ann");
  keepDraft("letter", null);
  expect(store.size).toBe(0);
});

it("takes over a draft of an older version once", () => {
  store.set("whitepaper-draft-memo", '{"text":"old"}');
  expect(readDraft("memo")).toEqual({ ...EMPTY, text: "old" });
  user(2);
  expect(readDraft("memo")).toEqual(EMPTY);
});

it("asks before signing out deletes something", () => {
  const ask = vi.fn(() => false);
  keepDraft("memo", { ...EMPTY, text: " " });
  expect(leaveDrafts(ask)).toBe(true);
  expect(ask).not.toHaveBeenCalled();
  keepDraft("memo", { ...EMPTY, text: "Milk" });
  expect(leaveDrafts(ask)).toBe(false);
  expect(readDraft("memo").text).toBe("Milk");
  expect(leaveDrafts(() => true)).toBe(true);
  expect(store.size).toBe(0);
});
