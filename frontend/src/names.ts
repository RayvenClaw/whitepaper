// Finding something by a part of its name.

/** Upper and lower case and accents make no difference, as when the server sorts names. */
const plain = (s: string) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase().replaceAll("ß", "ss");
export const has = (name: string, typed: string) => plain(name).includes(plain(typed.trim()));

/** Tags a page can show at once without becoming hard to use. */
export const FEW = 40;
type Named = { id: number; name: string; document_count: number };
/**
 * Of many tags those worth showing: what fits the typed text, or the most used while there is none.
 * `more`: how many were left out. The order stays that of `all`.
 */
export function shortlist<T extends Named>(all: T[], typed: string, few = FEW): { shown: T[]; more: number } {
  if (typed.trim()) {
    const fits = all.filter((t) => has(t.name, typed));
    return { shown: fits.slice(0, few), more: Math.max(0, fits.length - few) };
  }
  if (all.length <= few) return { shown: all, more: 0 };
  const top = new Set([...all].sort((a, b) => b.document_count - a.document_count).slice(0, few));
  return { shown: all.filter((t) => top.has(t)), more: all.length - few };
}
