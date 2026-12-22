/** "1-2, 4" → [[1, 2], [4]]; `null` if it is not a list of pages from 1 to `max`. */
export function parsePages(spec: string, max = Number.POSITIVE_INFINITY): number[][] | null {
  const out: number[][] = [];
  for (const part of spec.split(",")) {
    const m = part.trim().match(/^(\d{1,6})(?:\s*-\s*(\d{1,6}))?$/);
    if (!m) return null;
    const from = Number(m[1]);
    const to = Number(m[2] ?? m[1]);
    if (from < 1 || to < from || to > max) return null;
    out.push(Array.from({ length: to - from + 1 }, (_, i) => from + i));
  }
  return out;
}
