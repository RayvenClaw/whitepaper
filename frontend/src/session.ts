import { signal } from "@preact/signals";
import { api, type Entity, type Page } from "./api";

export interface Me { user: { id: number; username: string; is_superuser: boolean; is_staff: boolean }; permissions: string[]; settings: Record<string, unknown> }
export const me = signal<Me | null>(null);
export const can = (perm: string) => !!me.value && (me.value.user.is_superuser || me.value.permissions.includes(perm));

export const tags = signal<Entity[]>([]);
export const correspondents = signal<Entity[]>([]);
export const docTypes = signal<Entity[]>([]);
export const storagePaths = signal<Entity[]>([]);

export async function loadEntities() {
  const get = (p: string) => api<Page<Entity>>(`/api/${p}/?page_size=100000`).then((r) => r.results).catch(() => []);
  [tags.value, correspondents.value, docTypes.value, storagePaths.value] = await Promise.all([get("tags"), get("correspondents"), get("document_types"), get("storage_paths")]);
}

export const nameOf = (list: Entity[], id: number | null | undefined) => (id == null ? "" : list.find((e) => e.id === id)?.name ?? `#${id}`);
