// Memos and letters: the server makes the PDF (src/compose.rs), and notes from other apps are read here.
import { ApiError, api, apiFetch } from "./api";
import type { Look } from "./prefs";

export interface Memo {
  title: string;
  /** Below the title, e.g. the date. */
  line: string;
  text: string;
  look: Look;
}
export interface Letter {
  sender: string;
  contact: string;
  recipient: string;
  place_date: string;
  subject: string;
  text: string;
  look: Look;
}

export async function makePdf(kind: "memo" | "letter", what: Memo | Letter): Promise<Blob> {
  const res = await apiFetch(`/api/compose/${kind}/`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify(what),
  });
  if (!res.ok) throw new ApiError(res.status, await res.json().catch(() => null));
  return res.blob();
}

/** The characters of a text that the PDF would lack. */
export const lost = (text: string) =>
  api<{ lost: string }>("/api/compose/lost/", { method: "POST", json: text }).then((r) => r.lost);

const two = (n: number) => String(n).padStart(2, "0");
export const isoDay = (d = new Date()) => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;
export const longDate = (d = new Date()) =>
  d.toLocaleDateString("en-GB", { day: "numeric", month: "long", year: "numeric" });

/** A title as a file name every system takes. */
export const pdfName = (title: string, fallback: string) =>
  `${
    title
      .replace(/[\\/:*?"<>|\p{Cc}\s]+/gu, " ")
      .trim()
      .slice(0, 120) || fallback
  }.pdf`;

interface Keep {
  title?: string;
  textContent?: string;
  listContent?: { text?: string; isChecked?: boolean }[];
  isTrashed?: boolean;
  userEditedTimestampUsec?: number;
}

/** A Markdown or text file, or a note from Google Keep's export. Null: it was in Keep's trash. */
export function readNote(name: string, text: string): { title: string; text: string; day: string } | null {
  const stem = name.replace(/\.[^.]*$/, "");
  const body = text.replace(/^\uFEFF/, "");
  if (/\.json$/i.test(name)) {
    let v: Keep;
    try {
      v = JSON.parse(body) as Keep;
    } catch {
      throw new Error("This is not a note from Google Keep.");
    }
    if (!v || !("title" in v || "textContent" in v || "listContent" in v))
      throw new Error("This is not a note from Google Keep.");
    if (v.isTrashed) return null;
    const list = (v.listContent ?? []).map((i) => `- [${i.isChecked ? "x" : " "}] ${i.text ?? ""}\n`).join("");
    const day = v.userEditedTimestampUsec ? isoDay(new Date(v.userEditedTimestampUsec / 1000)) : "";
    return { title: v.title?.trim() || stem, text: (v.textContent ?? "") + list, day };
  }
  const heading = body.trimStart().match(/^# (.*)\r?\n?/);
  if (heading)
    return { title: heading[1].trim(), text: body.trimStart().slice(heading[0].length).trimStart(), day: "" };
  return { title: stem, text: body, day: "" };
}
