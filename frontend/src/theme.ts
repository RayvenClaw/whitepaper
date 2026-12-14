import { signal } from "@preact/signals";
import { api } from "./api";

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
export function setTheme(t: Theme, settings?: Record<string, unknown>) {
  theme.value = t;
  apply(t);
  if (settings) {
    const next = {
      ...settings,
      dark_mode: { ...(settings.dark_mode as object | undefined), use_system: t === "system", enabled: t === "dark" },
    };
    void api("/api/ui_settings/", { method: "POST", json: { settings: next } }).catch(() => {});
  }
}

/** First visit on this browser: adopt the choice stored with the account. */
export function adoptServerTheme(settings: Record<string, unknown>) {
  if (localStorage.getItem("wp_theme") !== null) return;
  const dm = settings.dark_mode as { use_system?: boolean; enabled?: boolean } | undefined;
  if (dm && dm.use_system === false) {
    theme.value = dm.enabled ? "dark" : "light";
    apply(theme.value);
  }
}
