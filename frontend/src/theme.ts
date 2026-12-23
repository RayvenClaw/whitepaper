import { signal } from "@preact/signals";
import { type Appearance, DEFAULTS, prefs, setPrefs } from "./prefs";
import { me, saveSettings } from "./session";

export type Theme = "system" | "light" | "dark";
const stored = (): Theme => {
  try {
    const t = localStorage.getItem("wp_theme");
    return t === "light" || t === "dark" ? t : "system";
  } catch {
    return "system";
  }
};

export const theme = signal<Theme>(stored());

function apply(t: Theme) {
  const root = document.documentElement;
  if (t === "system") root.removeAttribute("data-theme");
  else root.setAttribute("data-theme", t);
  try {
    if (t === "system") localStorage.removeItem("wp_theme");
    else localStorage.setItem("wp_theme", t);
  } catch {
    /* ignore */
  }
}

/** Switch theme now; also remember it in the user's UI settings (same keys as paperless-ngx's `dark_mode`). */
export function setTheme(t: Theme) {
  theme.value = t;
  apply(t);
  void saveSettings((s) => ({
    ...s,
    dark_mode: { ...(s.dark_mode as object | undefined), use_system: t === "system", enabled: t === "dark" },
  })).catch(() => {});
}

/** First visit on this browser: adopt the choice stored with the account. */
export function adoptServerTheme(settings: Record<string, unknown>) {
  if (stored() !== "system") return;
  const dm = settings.dark_mode as { use_system?: boolean; enabled?: boolean } | undefined;
  if (dm && dm.use_system === false) {
    theme.value = dm.enabled ? "dark" : "light";
    apply(theme.value);
  }
}

/** Colour, sizes and so on: what differs from the usual stands on <html>, and here for the next visit (theme.js). */
export function applyAppearance() {
  if (!me.value) return;
  const a = prefs().appearance;
  const special: Partial<Record<keyof Appearance, string>> = {};
  for (const k of Object.keys(DEFAULTS.appearance) as (keyof Appearance)[]) {
    if (a[k] === DEFAULTS.appearance[k]) document.documentElement.removeAttribute(`data-${k}`);
    else {
      document.documentElement.setAttribute(`data-${k}`, a[k]);
      special[k] = a[k];
    }
  }
  try {
    localStorage.setItem("wp_appearance", JSON.stringify(special));
  } catch {
    /* the page then changes its look once the account is known */
  }
}
export const setAppearance = (patch: Partial<Appearance>) =>
  setPrefs({ appearance: { ...prefs().appearance, ...patch } });
