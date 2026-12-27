// What was written but not saved yet. It stays in this browser, for the account that wrote it.
import { me } from "./session";

export type Kind = "memo" | "letter";
export interface Draft {
  title: string;
  text: string;
  recipient: string;
  placeDate: string;
  /** Undefined until changed: then that of the last letter. */
  sender?: string;
  contact?: string;
}
export const EMPTY: Draft = { title: "", text: "", recipient: "", placeDate: "" };
const KINDS: Kind[] = ["memo", "letter"];
/** Until version 0.11.1 all who used this browser had the same. */
const oldKey = (k: Kind) => `whitepaper-draft-${k}`;
const key = (k: Kind) => `whitepaper-draft-${me.value?.user.id}-${k}`;

export function readDraft(k: Kind): Draft {
  try {
    const old = localStorage.getItem(oldKey(k));
    if (old) {
      if (!localStorage.getItem(key(k))) localStorage.setItem(key(k), old);
      localStorage.removeItem(oldKey(k));
    }
    return { ...EMPTY, ...(JSON.parse(localStorage.getItem(key(k)) ?? "{}") as Partial<Draft>) };
  } catch {
    return EMPTY;
  }
}

export function keepDraft(k: Kind, d: Draft | null) {
  try {
    if (d) localStorage.setItem(key(k), JSON.stringify(d));
    else localStorage.removeItem(key(k));
  } catch {
    // without storage a draft lasts as long as the page
  }
}

/** Before signing out: what the account wrote is not for the next one at this computer. False to stay after all. */
export function leaveDrafts(ask: (question: string) => boolean): boolean {
  const written = KINDS.filter((k) => {
    const d = readDraft(k);
    return d.title.trim() || d.text.trim();
  });
  if (
    written.length &&
    !ask(`The ${written.join(" and the ")} you have not saved is deleted from this browser. Sign out?`)
  )
    return false;
  for (const k of KINDS) keepDraft(k, null);
  return true;
}
