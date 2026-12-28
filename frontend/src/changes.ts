import type { Doc } from "./api";

type Fields = Partial<Doc>;
type Field = Doc["custom_fields"][number];
const same = (a: unknown, b: unknown) => JSON.stringify(a ?? null) === JSON.stringify(b ?? null);
const ordered = (l?: number[]) => [...(l ?? [])].sort((a, b) => a - b);

/** What is different in `now`. The order of tags carries no meaning. */
export function changes<T extends object>(was: T, now: T): Partial<T> {
  return Object.fromEntries(
    Object.entries(now).filter(([k, v]) => {
      const old = was[k as keyof T];
      return k === "tags" ? !same(ordered(old as number[]), ordered(v)) : !same(old, v);
    }),
  ) as Partial<T>;
}

/** The changes from `was` to `now`, made to what the server has by now: `there`. */
export function rebase(was: Fields, now: Fields, there: Fields): Fields {
  const out = changes(was, now);
  if (out.tags) {
    const [old, mine] = [was.tags ?? [], out.tags];
    const kept = (there.tags ?? []).filter((t) => mine.includes(t) || !old.includes(t));
    out.tags = [...kept, ...mine.filter((t) => !old.includes(t) && !kept.includes(t))];
  }
  if (out.custom_fields) {
    const [old, mine] = [was.custom_fields ?? [], out.custom_fields];
    const of = (l: Field[], f: number) => l.find((x) => x.field === f);
    const touched = (f: number) => !same(of(old, f), of(mine, f));
    const theirs = there.custom_fields ?? [];
    out.custom_fields = [
      ...theirs.flatMap((x) => (touched(x.field) ? (of(mine, x.field) ?? []) : x)),
      ...mine.filter((x) => touched(x.field) && !of(theirs, x.field)),
    ];
  }
  return out;
}
