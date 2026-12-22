import { signal } from "@preact/signals";
import { api, type CustomField, type Entity, type Page, type SavedView } from "./api";

export interface Me {
  user: { id: number; username: string; is_superuser: boolean; is_staff: boolean; groups: number[] };
  permissions: string[];
  settings: Record<string, unknown>;
}
export const me = signal<Me | null>(null);
export const can = (perm: string) => !!me.value && (me.value.user.is_superuser || me.value.permissions.includes(perm));

/** Change some of the account's UI settings; the rest is sent back as it was. */
export async function saveSettings(patch: Record<string, unknown>) {
  if (!me.value) return;
  const settings = { ...me.value.settings, ...patch };
  me.value = { ...me.value, settings };
  await api("/api/ui_settings/", { method: "POST", json: { settings } });
}

/** Saved views shown on the dashboard (kept in the UI settings, like paperless-ngx does). */
export const dashboardViews = () =>
  (me.value?.settings.saved_views as { dashboard_views_visible_ids?: number[] } | undefined)
    ?.dashboard_views_visible_ids ?? [];
export const setDashboardViews = (ids: number[]) =>
  saveSettings({
    saved_views: { ...(me.value?.settings.saved_views as object | undefined), dashboard_views_visible_ids: ids },
  });

/** The list a document was opened from, for going through it with "Previous" and "Next". */
export const queue = signal<{ ids: number[]; href: string } | null>(null);

export const tags = signal<Entity[]>([]);
export const correspondents = signal<Entity[]>([]);
export const docTypes = signal<Entity[]>([]);
export const storagePaths = signal<Entity[]>([]);

export const customFields = signal<CustomField[]>([]);
export const savedViews = signal<SavedView[]>([]);

export async function loadViews() {
  savedViews.value = await api<Page<SavedView>>("/api/saved_views/?page_size=1000")
    .then((r) => r.results)
    .catch(() => []);
}

export async function loadEntities() {
  void loadViews();
  customFields.value = await api<Page<CustomField>>("/api/custom_fields/?page_size=1000")
    .then((r) => r.results)
    .catch(() => []);
  const get = (p: string) =>
    api<Page<Entity>>(`/api/${p}/?page_size=100000`)
      .then((r) => r.results)
      .catch(() => []);
  [tags.value, correspondents.value, docTypes.value, storagePaths.value] = await Promise.all([
    get("tags"),
    get("correspondents"),
    get("document_types"),
    get("storage_paths"),
  ]);
}

export const nameOf = (list: Entity[], id: number | null | undefined) =>
  id == null ? "" : (list.find((e) => e.id === id)?.name ?? `#${id}`);
