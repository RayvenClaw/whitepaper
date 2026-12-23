// The entries of the menu: who sees which, and how the user arranged them.
import type { SavedView } from "./api";
import type { IconName } from "./icons";
import { arrange, type Prefs, prefs } from "./prefs";
import { params } from "./router";
import { viewHref } from "./rules";
import { can, countWaiting, me, savedViews } from "./session";

export interface Entry {
  key: string;
  href: string;
  label: string;
  icon: IconName;
  /** The permission it needs; "@admin": superusers only. */
  perm?: string;
}
export const MENU: { title: string; entries: Entry[] }[] = [
  {
    title: "",
    entries: [
      { key: "dashboard", href: "/dashboard", label: "Dashboard", icon: "home" },
      { key: "documents", href: "/documents", label: "Documents", icon: "doc", perm: "view_document" },
      { key: "inbox", href: "/documents?inbox=true", label: "Inbox", icon: "inbox", perm: "view_document" },
    ],
  },
  {
    title: "Add",
    entries: [
      { key: "upload", href: "/upload", label: "Upload", icon: "upload", perm: "add_document" },
      { key: "scan", href: "/upload/scan", label: "Scan", icon: "camera", perm: "add_document" },
      { key: "write", href: "/write", label: "Write", icon: "edit", perm: "add_document" },
    ],
  },
  {
    title: "Organise",
    entries: [
      { key: "manage", href: "/manage", label: "Manage", icon: "label" },
      { key: "emergency", href: "/emergency", label: "Emergency folder", icon: "aid", perm: "view_document" },
      { key: "trash", href: "/trash", label: "Trash", icon: "trash", perm: "view_document" },
    ],
  },
  {
    title: "Server",
    entries: [
      { key: "tasks", href: "/tasks", label: "Tasks", icon: "task", perm: "view_paperlesstask" },
      { key: "admin", href: "/admin", label: "Users & groups", icon: "person", perm: "view_user" },
      { key: "backup", href: "/backup", label: "Backup", icon: "backup", perm: "@admin" },
      { key: "status", href: "/status", label: "System", icon: "system", perm: "@admin" },
    ],
  },
];
/** Always there, below everything else: whoever hides too much finds the way back. */
export const SETTINGS: Entry = { key: "settings", href: "/settings", label: "Settings", icon: "settings" };

const allowed = ({ perm }: Entry) => !perm || (perm === "@admin" ? !!me.value?.user.is_superuser : can(perm));

/** After something that may have changed the numbers in the menu. */
export const recount = () => {
  if (me.value && prefs().menuCounts) void countWaiting();
};

/** The groups with the entries this account may use, in the chosen order, hidden ones included. */
export const groups = (p: Pick<Prefs, "menuOrder"> = prefs()) =>
  MENU.map(({ title, entries }) => {
    const mine = entries.filter(allowed);
    const keys = arrange(
      mine.map((e) => e.key),
      p.menuOrder,
    );
    return { title, entries: keys.map((k) => mine.find((e) => e.key === k)!) };
  }).filter((g) => g.entries.length);

/** Saved views in the order chosen for the menu, hidden ones included. */
export const orderedViews = (): SavedView[] => {
  const ids = arrange(
    savedViews.value.map((v) => v.id),
    prefs().viewOrder,
  );
  return ids.map((id) => savedViews.value.find((v) => v.id === id)!);
};
export const menuViews = () => orderedViews().filter((v) => !prefs().hiddenViews.includes(v.id));

/** The entry or saved view (`view:3`) an address belongs to. */
export function activeKey(path: string): string {
  const list = path.replace(/[?&]page=\d+$/, "");
  const view = savedViews.value.find((v) => viewHref(v) === list);
  if (view) return `view:${view.id}`;
  const at = path.split("?")[0];
  if (at === "/documents" && params(path).get("inbox") === "true") return "inbox";
  const all = [...MENU.flatMap((g) => g.entries), SETTINGS].filter((e) => !e.href.includes("?"));
  const fits = all.filter((e) => at === e.href || at.startsWith(`${e.href}/`));
  // /upload/scan is Scan, not Upload
  return fits.sort((a, b) => b.href.length - a.href.length)[0]?.key ?? "";
}

/** The address of the page shown first. */
export function startHref(): string {
  const { start } = prefs();
  const view = savedViews.value.find((v) => `view:${v.id}` === start);
  if (view) return viewHref(view);
  const entry = MENU.flatMap((g) => g.entries).find((e) => e.key === start);
  return entry && allowed(entry) ? entry.href : "/dashboard";
}
