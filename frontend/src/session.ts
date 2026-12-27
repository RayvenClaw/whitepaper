import { signal } from "@preact/signals";
import { api, type CustomField, type Entity, type Page, qs, type SavedView } from "./api";

type Settings = Record<string, unknown>;
export interface Me {
  user: { id: number; username: string; is_superuser: boolean; is_staff: boolean; groups: number[] };
  permissions: string[];
  settings: Settings;
  /** What this server is, and where its source code can be had. */
  about?: { version: string; source: string | null };
}
export const me = signal<Me | null>(null);
export const can = (perm: string) => !!me.value && (me.value.user.is_superuser || me.value.permissions.includes(perm));

/** The archive's name, which an administrator may have changed. */
export const appName = () => (me.value?.settings.app_title as string | null | undefined) || "whitepaper";

let saving: Promise<unknown> = Promise.resolve();
/** Changes that the server has not confirmed yet. */
let open = 0;
// closed or loaded anew right after a change: the browser still sends this one, and nobody waits for it
addEventListener("pagehide", () => {
  if (!open || !me.value) return;
  const json = { settings: me.value.settings };
  void api("/api/ui_settings/", { method: "POST", json, keepalive: true }).catch(() => {});
});
/**
 * Change some of the account's UI settings. It shows at once. What the server has is read again before it is
 * replaced, one change after the other, so that nothing set in another tab or by another app is lost.
 */
export function saveSettings(change: (s: Settings) => Settings): Promise<void> {
  if (!me.value) return Promise.resolve();
  me.value = { ...me.value, settings: change(me.value.settings) };
  open++;
  const run = saving.then(async () => {
    const now = (await api<Me>("/api/ui_settings/")).settings;
    try {
      await api("/api/ui_settings/", { method: "POST", json: { settings: change(now) } });
    } catch (e) {
      // it was not kept, so it must not look as if it was
      if (me.value) me.value = { ...me.value, settings: now };
      throw e;
    }
  });
  saving = run.catch(() => {}).finally(() => open--);
  return run;
}

/** Saved views shown on the dashboard (kept in the UI settings, like paperless-ngx does), in their order. */
export const dashboardViews = () =>
  (me.value?.settings.saved_views as { dashboard_views_visible_ids?: number[] } | undefined)
    ?.dashboard_views_visible_ids ?? [];
export const setDashboardViews = (ids: number[]) =>
  saveSettings((s) => ({
    ...s,
    saved_views: { ...(s.saved_views as object | undefined), dashboard_views_visible_ids: ids },
  }));

/** The list a document was opened from, for going through it with "Previous" and "Next". */
export const queue = signal<{ ids: number[]; href: string } | null>(null);

export const tags = signal<Entity[]>([]);
export const correspondents = signal<Entity[]>([]);
export const docTypes = signal<Entity[]>([]);
export const storagePaths = signal<Entity[]>([]);

export const customFields = signal<CustomField[]>([]);
export const savedViews = signal<SavedView[]>([]);

/** What waits for the user, shown in the menu: documents in the inbox and tasks that failed. */
export const waiting = signal<{ inbox?: number; tasks?: number; backup?: number }>({});
/** When the last backups were looked at: they change once a day, not with every page. */
let backupsAt = 0;
let badBackup: number | undefined;
/** Whether the last backup failed. Nobody looks at that page every day, and a backup is missed when it is too late. */
async function lastBackup() {
  if (!me.value?.user.is_superuser) return undefined;
  if (Date.now() - backupsAt > 10 * 60_000) {
    backupsAt = Date.now();
    const runs = await api<{ status: string }[]>("/api/backup/runs/").catch(() => []);
    badBackup = runs[0] && ["failed", "partial"].includes(runs[0].status) ? 1 : undefined;
  }
  return badBackup;
}
export async function countWaiting() {
  const [inbox, failed, backup] = await Promise.all([
    can("view_document")
      ? api<Page<unknown>>(`/api/documents/?${qs({ is_in_inbox: true, page_size: 1, fields: "id" })}`).catch(() => null)
      : null,
    can("view_paperlesstask")
      ? api<{ needs_attention: number }>("/api/tasks/status_counts/?acknowledged=false").catch(() => null)
      : null,
    lastBackup(),
  ]);
  waiting.value = { inbox: inbox?.count, tasks: failed?.needs_attention, backup };
}

/** All there are of something; nothing where the account may not see any. */
const all = async <T>(kind: string, perm: string): Promise<T[]> =>
  can(perm)
    ? api<Page<T>>(`/api/${kind}/?page_size=100000`)
        .then((r) => r.results)
        .catch(() => [])
    : [];

export async function loadViews() {
  savedViews.value = await all("saved_views", "view_savedview");
}

/** Whether the lists above are here yet: an empty one means nothing before. */
export const loaded = signal(false);
export async function loadEntities() {
  const views = loadViews();
  customFields.value = await all("custom_fields", "view_customfield");
  [tags.value, correspondents.value, docTypes.value, storagePaths.value] = await Promise.all([
    all<Entity>("tags", "view_tag"),
    all<Entity>("correspondents", "view_correspondent"),
    all<Entity>("document_types", "view_documenttype"),
    all<Entity>("storage_paths", "view_storagepath"),
  ]);
  await views;
  loaded.value = true;
}
/** What the account saw is nothing for the one who signs in next. */
export function forgetEntities() {
  loaded.value = false;
  backupsAt = 0;
  for (const list of [tags, correspondents, docTypes, storagePaths, customFields, savedViews]) list.value = [];
}

export const nameOf = (list: Entity[], id: number | null | undefined) =>
  id == null ? "" : (list.find((e) => e.id === id)?.name ?? `#${id}`);
