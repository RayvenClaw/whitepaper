import { signal } from "@preact/signals";

export const path = signal(location.pathname + location.search);

/** Asked before leaving the page for another address; a page with unsaved input sets it and answers false to stay. */
type Guard = (to?: string) => boolean;
let guard: Guard | null = null;
export const setGuard = (g: Guard | null) => {
  guard = g;
};
export const mayLeave = (to?: string) => !guard || guard(to);

addEventListener("popstate", () => {
  // the browser has already moved: staying means putting the address back
  const to = location.pathname + location.search;
  if (mayLeave(to)) path.value = to;
  else history.pushState(null, "", path.value);
});

/** Returns false if the current page did not want to be left. */
export function navigate(to: string, replace = false): boolean {
  if (!mayLeave(to)) return false;
  if (replace) history.replaceState(null, "", to);
  else history.pushState(null, "", to);
  path.value = to;
  scrollTo(0, 0);
  return true;
}

export function match(pattern: string, p: string): Record<string, string> | null {
  const [pathname] = p.split("?");
  const a = pattern.split("/"),
    b = pathname.split("/");
  if (a.length !== b.length) return null;
  const out: Record<string, string> = {};
  for (let i = 0; i < a.length; i++) {
    if (a[i].startsWith(":")) {
      try {
        out[a[i].slice(1)] = decodeURIComponent(b[i]);
      } catch {
        return null; // a % that stands for nothing
      }
    } else if (a[i] !== b[i]) return null;
  }
  return out;
}

export const params = (p = path.value) => new URLSearchParams(p.split("?")[1] ?? "");
