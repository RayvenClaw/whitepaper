import { signal } from "@preact/signals";

export const path = signal(location.pathname + location.search);
addEventListener("popstate", () => (path.value = location.pathname + location.search));

export function navigate(to: string, replace = false) {
  if (replace) history.replaceState(null, "", to);
  else history.pushState(null, "", to);
  path.value = to;
  scrollTo(0, 0);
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
