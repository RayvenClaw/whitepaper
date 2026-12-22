import { signal } from "@preact/signals";

export const path = signal(location.pathname + location.search);

/** Asked before leaving the page; a page with unsaved input sets it and answers false to stay. */
let guard: (() => boolean) | null = null;
export const setGuard = (g: (() => boolean) | null) => {
  guard = g;
};
export const mayLeave = () => !guard || guard();

addEventListener("popstate", () => {
  // the browser has already moved: staying means putting the address back
  if (mayLeave()) path.value = location.pathname + location.search;
  else history.pushState(null, "", path.value);
});

/** Returns false if the current page did not want to be left. */
export function navigate(to: string, replace = false): boolean {
  if (!mayLeave()) return false;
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
    if (a[i].startsWith(":")) out[a[i].slice(1)] = decodeURIComponent(b[i]);
    else if (a[i] !== b[i]) return null;
  }
  return out;
}

export const params = (p = path.value) => new URLSearchParams(p.split("?")[1] ?? "");
