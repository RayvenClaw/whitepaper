// What the user chose for this web interface; kept with the account, so it is the same on every computer.
import type { DateFormat, TimeFormat } from "./dates";
import { me, saveSettings } from "./session";

/** Labels a new document gets. */
export interface About {
  tags: number[];
  correspondent: number | null;
  document_type: number | null;
  /** 2026-12-31; empty: the server finds the date in the text. */
  created: string;
}
export const NOTHING: About = { tags: [], correspondent: null, document_type: null, created: "" };

export interface Template {
  name: string;
  title: string;
  text: string;
}
export interface Look {
  font: "sans" | "serif" | "mono";
  size: number;
  us_letter: boolean;
}
export type Section = "stats" | "deadlines" | "inbox" | "views" | "types" | "recent";
/** Columns of the document list by key; `cf:3` is the custom field 3. */
export type Column = string;
/** The parts of a document's page that can be folded. */
export type Panel = "notes" | "tools" | "similar" | "content";

/** How everything looks. Each choice becomes a data attribute of the page (see theme.ts and style.css). */
export interface Appearance {
  accent: "teal" | "blue" | "indigo" | "purple" | "pink" | "brick" | "gold" | "green" | "grey";
  size: "small" | "normal" | "large" | "larger";
  density: "normal" | "compact";
  corners: "square" | "normal" | "round";
  width: "normal" | "full";
  menu: "full" | "icons";
}

export interface Prefs {
  upload: About;
  /** Saving a document takes it out of the inbox. */
  saveReviews: boolean;

  appearance: Appearance;
  dateFormat: DateFormat;
  timeFormat: TimeFormat;
  /** Single letters do something where nothing is typed (keys.ts). */
  keys: boolean;

  /** The page shown first: the key of a menu entry, or `view:3`. */
  start: string;
  menuOrder: string[];
  hiddenMenu: string[];
  /** Saved views in the menu. */
  viewOrder: number[];
  hiddenViews: number[];
  menuCounts: boolean;

  sectionOrder: Section[];
  hiddenSections: Section[];
  /** Documents in each part of the dashboard. */
  cards: number;
  /** How long a missed deadline stays on the dashboard. */
  deadlineDays: number;

  /** The columns of the document list, in their order. Not set: the usual ones without `hiddenColumns`. */
  columns?: Column[];
  hiddenColumns: Column[];
  listView: "table" | "cards";
  thumbs: "small" | "medium" | "large";
  pageSize: number;
  ordering: string;
  /** Labels sorted by how often they are used rather than by name. */
  byUse: boolean;

  previewSide: "left" | "right" | "off";
  openPanels: Panel[];
  tagPicker: "all" | "list";
  afterSave: "stay" | "next";
  askTrash: boolean;

  /** How long a new share link is valid; empty: without end. */
  shareDays: string;
  shareVersion: "archive" | "original";

  /** The custom field that says until when something has to be done. */
  deadlineField: number | null;
  emergencyTag: number | null;
  emergencyNote: string;
  look: Look;
  memoTemplates: Template[];
  letterTemplates: Template[];
  contacts: string[];
  sender: string;
  senderContact: string;
  place: string;
}

export const DEFAULTS: Prefs = {
  upload: NOTHING,
  saveReviews: false,
  appearance: {
    accent: "teal",
    size: "normal",
    density: "normal",
    corners: "normal",
    width: "normal",
    menu: "full",
  },
  dateFormat: "auto",
  timeFormat: "auto",
  keys: true,
  start: "dashboard",
  menuOrder: [],
  hiddenMenu: [],
  viewOrder: [],
  hiddenViews: [],
  menuCounts: true,
  sectionOrder: [],
  hiddenSections: [],
  cards: 8,
  deadlineDays: 14,
  hiddenColumns: [],
  listView: "table",
  thumbs: "small",
  pageSize: 25,
  ordering: "",
  byUse: false,
  previewSide: "left",
  openPanels: [],
  tagPicker: "all",
  afterSave: "stay",
  askTrash: true,
  shareDays: "7",
  shareVersion: "archive",
  deadlineField: null,
  emergencyTag: null,
  emergencyNote: "",
  look: { font: "sans", size: 11, us_letter: false },
  memoTemplates: [
    {
      name: "Meeting",
      title: "Meeting on {date}",
      text: "## Present\n- \n\n## Topics\n- \n\n## Decisions\n- \n\n## To do\n- [ ] ",
    },
    {
      name: "Phone call",
      title: "Phone call on {date}",
      text: "**With:** \n**About:** \n\n\n## Agreed\n- ",
    },
    { name: "Checklist", title: "Checklist", text: "- [ ] \n- [ ] \n- [ ] " },
  ],
  letterTemplates: [
    {
      name: "Cancel a contract",
      title: "Cancellation of contract no. ",
      text: "Dear Sir or Madam,\n\nI hereby cancel the contract named above with effect from the next possible date.\n\nPlease confirm the cancellation and the date on which the contract ends in writing.\n\nYours faithfully,\n",
    },
    {
      name: "Object to an invoice",
      title: "Objection to invoice no. ",
      text: "Dear Sir or Madam,\n\nI object to the invoice named above for the following reason:\n\n\n\nPlease check it and send me a corrected invoice.\n\nYours faithfully,\n",
    },
    {
      name: "Change of address",
      title: "Change of address",
      text: "Dear Sir or Madam,\n\nmy address has changed. From {date} on, please write to me at:\n\n\n\nYours faithfully,\n",
    },
  ],
  contacts: [],
  sender: "",
  senderContact: "",
  place: "",
};

export const prefs = (): Prefs => {
  const mine = me.value?.settings.whitepaper as Partial<Prefs> | undefined;
  return { ...DEFAULTS, ...mine, appearance: { ...DEFAULTS.appearance, ...mine?.appearance } };
};
/** Undefined puts a choice back to what it was in the beginning. */
export const setPrefs = (patch: { [K in keyof Prefs]?: Prefs[K] | undefined }) =>
  saveSettings((s) => {
    const next: Record<string, unknown> = { ...(s.whitepaper as object | undefined), ...patch };
    for (const k of Object.keys(next)) if (next[k] === undefined) delete next[k];
    return { ...s, whitepaper: next };
  });

/**
 * `all` in the order the user chose. What was not there when they chose stands where it stands in `all`:
 * after the one before it.
 */
export function arrange<T>(all: T[], order: T[]): T[] {
  const out = order.filter((x, i) => all.includes(x) && order.indexOf(x) === i);
  all.forEach((x, i) => {
    if (!out.includes(x)) out.splice(i ? out.indexOf(all[i - 1]) + 1 : 0, 0, x);
  });
  return out;
}

export const SECTIONS: [Section, string][] = [
  ["stats", "Numbers"],
  ["deadlines", "Deadlines"],
  ["inbox", "Inbox"],
  ["views", "Saved views"],
  ["types", "Document types and files"],
  ["recent", "Recently added"],
];

/** Key, heading, and what the server calls the order by it. */
export const COLUMNS: [Column, string, string?][] = [
  ["preview", "Preview"],
  ["title", "Title", "title"],
  ["correspondent", "Correspondent", "correspondent__name"],
  ["type", "Type", "document_type__name"],
  ["tags", "Tags"],
  ["created", "Created", "created"],
  ["storage", "Storage path", "storage_path__name"],
  ["asn", "Serial number", "archive_serial_number"],
  ["pages", "Pages", "page_count"],
  ["added", "Added", "added"],
  ["modified", "Changed", "modified"],
];
const USUAL = ["preview", "title", "correspondent", "type", "tags", "created"];
/** The columns to show. The title is always there: it leads to the document. */
export function columnsOf(p: Pick<Prefs, "columns" | "hiddenColumns">): Column[] {
  const c = p.columns ?? USUAL.filter((x) => !p.hiddenColumns.includes(x));
  return c.includes("title") ? c : ["title", ...c];
}

/** The chosen order of labels: by name as they come, or the most used first. */
export const sorted = <T extends { document_count: number }>(list: T[]): T[] =>
  prefs().byUse ? [...list].sort((a, b) => b.document_count - a.document_count) : list;

/** The name in an address: its first line. */
export const nameIn = (address: string) => address.split("\n")[0].trim();
export const byName = (addresses: string[]) => [...addresses].sort((a, b) => nameIn(a).localeCompare(nameIn(b)));
