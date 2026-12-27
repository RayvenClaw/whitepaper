// What the quick finder offers for a few letters, besides documents.
import type { Doc, Entity } from "./api";
import type { IconName } from "./icons";

export interface Hit {
  key: string;
  label: string;
  /** What it is, or what is known about it. */
  note: string;
  icon: IconName;
  href: string;
  /** Set if it is a document, for its picture. */
  doc?: Pick<Doc, "id" | "modified">;
}

const plain = (s: string) => s.toLowerCase().normalize("NFD").replace(/\p{M}/gu, "").replace(/ß/g, "ss");

/** How well a name fits: 0 the best, null not at all. Every word has to occur; the beginning of one counts more. */
export function rank(name: string, query: string): number | null {
  const n = plain(name);
  const q = plain(query).trim();
  if (!q) return null;
  if (n === q) return 0;
  if (n.startsWith(q)) return 1;
  const words = n.split(/[^\p{L}\p{N}]+/u);
  let worst = 2;
  for (const w of q.split(/\s+/)) {
    if (words.some((x) => x.startsWith(w))) continue;
    if (!n.includes(w)) return null;
    worst = 3;
  }
  return worst;
}

/** The best of a list, those with more documents first where they fit as well. */
export function best<T extends { name: string }>(list: T[], query: string, most: number): T[] {
  return list
    .map((x) => ({ x, at: rank(x.name, query) }))
    .filter((r): r is { x: T; at: number } => r.at !== null)
    .sort((a, b) => a.at - b.at || count(b.x) - count(a.x) || a.x.name.localeCompare(b.x.name))
    .slice(0, most)
    .map((r) => r.x);
}
const count = (x: object) => (x as Partial<Entity>).document_count ?? 0;

/** The words of a query as the server takes them, the last one as the beginning of a word: it may not be finished yet. */
export function unfinished(query: string): string {
  const q = query.trim();
  return /[\p{L}\p{N}]$/u.test(q) && !/["*:]/.test(q) ? `${q}*` : q;
}
