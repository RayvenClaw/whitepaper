// What the user chose for this web interface; kept with the account, so it is the same on every computer.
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
export type Section = "deadlines" | "inbox" | "views" | "types" | "recent";
export type Column = "preview" | "correspondent" | "type" | "tags";

export interface Prefs {
  upload: About;
  /** Saving a document takes it out of the inbox. */
  saveReviews: boolean;
  hiddenColumns: Column[];
  hiddenSections: Section[];
  /** Labels sorted by how often they are used rather than by name. */
  byUse: boolean;
  ordering: string;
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
  hiddenColumns: [],
  hiddenSections: [],
  byUse: false,
  ordering: "",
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

export const prefs = (): Prefs => ({
  ...DEFAULTS,
  ...(me.value?.settings.whitepaper as Partial<Prefs> | undefined),
});
export const setPrefs = (patch: Partial<Prefs>) =>
  saveSettings({ whitepaper: { ...(me.value?.settings.whitepaper as object | undefined), ...patch } });

/** The chosen order of labels: by name as they come, or the most used first. */
export const sorted = <T extends { document_count: number }>(list: T[]): T[] =>
  prefs().byUse ? [...list].sort((a, b) => b.document_count - a.document_count) : list;
