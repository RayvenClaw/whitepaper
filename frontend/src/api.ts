import { signal } from "@preact/signals";

/** null = not checked yet, false = signed out, true = signed in (HttpOnly session cookie). */
export const authed = signal<boolean | null>(null);

export interface Page<T> {
  count: number;
  next: string | null;
  previous: string | null;
  all: number[];
  results: T[];
}
export interface Note {
  id: number;
  note: string;
  created: string;
  user: { username: string } | null;
}
export interface Doc {
  id: number;
  title: string;
  content: string;
  correspondent: number | null;
  document_type: number | null;
  storage_path: number | null;
  tags: number[];
  created: string;
  created_date: string;
  added: string;
  modified: string;
  archive_serial_number: number | null;
  original_file_name: string | null;
  archived_file_name: string | null;
  mime_type: string;
  page_count: number | null;
  notes: Note[];
  owner: number | null;
  user_can_change: boolean;
  custom_fields: { field: number; value: unknown }[];
  __search_hit__?: { highlights: string; score: number };
}
export interface CustomField {
  id: number;
  name: string;
  data_type: string;
  extra_data: { select_options?: { id: string; label: string }[] | null; default_currency?: string | null } | null;
  document_count: number;
}
export interface SavedView {
  id: number;
  name: string;
  sort_field: string | null;
  sort_reverse: boolean;
  filter_rules: { rule_type: number; value: string | null }[];
  user_can_change: boolean;
  owner: number | null;
}
export interface Entity {
  text_color?: string;
  id: number;
  name: string;
  slug: string;
  document_count: number;
  match: string;
  matching_algorithm: number;
  is_insensitive: boolean;
  color?: string;
  is_inbox_tag?: boolean;
  path?: string;
}
export interface Task {
  id: number;
  task_id: string;
  task_type: string;
  task_type_display: string;
  status: "pending" | "started" | "success" | "failure" | "revoked";
  date_created: string;
  input_data: { filename?: string } | null;
  result_data: {
    document_id?: number;
    error_message?: string;
    reason?: string;
    duplicate_of?: number;
    /** What did not work although the document is there, such as a page that could not be read. */
    notes?: string[];
  } | null;
  related_document_ids: number[];
  acknowledged: boolean;
}
export interface User {
  id: number;
  username: string;
  first_name: string;
  last_name: string;
  email: string;
  is_superuser: boolean;
  is_staff: boolean;
  is_active: boolean;
  is_mfa_enabled?: boolean;
  groups: number[];
  user_permissions: string[];
  inherited_permissions: string[];
}
export interface Group {
  id: number;
  name: string;
  permissions: string[];
}
export interface ShareLink {
  id: number;
  slug: string;
  created: string;
  expiration: string | null;
  document: number;
  document_title: string | null;
  file_version: "archive" | "original";
}

/** What went wrong when it was not whitepaper that answered but a proxy in front of it, which does not say in its JSON. */
const without = (status: number) =>
  status === 413
    ? "This is larger than the proxy in front of the server lets through."
    : status >= 502 && status <= 504
      ? "The server does not answer right now. Try again in a moment."
      : `The server answered with an error (${status}).`;

export class ApiError extends Error {
  constructor(
    public status: number,
    public body: unknown,
  ) {
    super(
      typeof body === "object" && body && "detail" in body
        ? String((body as { detail: unknown }).detail)
        : without(status),
    );
  }
}

/** fetch() that says in plain words when nobody could be reached; browsers say "Failed to fetch" and the like. */
const reach = (path: string, init: RequestInit) =>
  fetch(path, init).catch((e) => {
    throw e instanceof TypeError ? new Error("No connection to the server.", { cause: e }) : e;
  });

export async function api<T = unknown>(path: string, init: RequestInit & { json?: unknown } = {}): Promise<T> {
  const headers = new Headers(init.headers);
  headers.set("X-Requested-With", "whitepaper");
  headers.set("Accept", "application/json; version=10");
  let body = init.body;
  if (init.json !== undefined) {
    headers.set("Content-Type", "application/json");
    body = JSON.stringify(init.json);
  }
  const res = await reach(path, { ...init, headers, body });
  if (res.status === 401 && authed.value && !path.startsWith("/api/auth/")) authed.value = false;
  if (res.status === 204) return undefined as T;
  const data = await res.json().catch(() => null);
  if (!res.ok) throw new ApiError(res.status, data);
  return data as T;
}

export const qs = (o: Record<string, string | number | boolean | undefined | null>) =>
  Object.entries(o)
    .filter(([, v]) => v !== undefined && v !== null && v !== "")
    .map(([k, v]) => `${encodeURIComponent(k)}=${encodeURIComponent(String(v))}`)
    .join("&");

export async function login(username: string, password: string, code?: string) {
  await api("/api/auth/login/", { method: "POST", json: { username, password, ...(code ? { code } : {}) } });
  authed.value = true;
}

export async function logout() {
  await api("/api/auth/logout/", { method: "POST" }).catch(() => {});
  authed.value = false;
}

/** fetch() for non-JSON requests (uploads, downloads): same-origin cookie plus the CSRF marker header. */
export function apiFetch(path: string, init: RequestInit = {}): Promise<Response> {
  const headers = new Headers(init.headers);
  headers.set("X-Requested-With", "whitepaper");
  return reach(path, { ...init, headers });
}

/** Documents whose file changed in this session, and when: the server says so only once it is done with them. */
const changed = new Map<number, number>();
export const fileChanged = (id: number) => changed.set(id, Date.now());
/**
 * The address of a document's file or thumbnail. The time of the last change stands in it: a browser keeps what it got for
 * that address and never has to ask again, and a file that changes gets another one.
 */
export const fileUrl = (d: { id: number; modified?: string }, what: "preview" | "thumb" | `page/${number}`) => {
  const v = changed.get(d.id) ?? d.modified;
  return `/api/documents/${d.id}/${what}/${v ? `?v=${encodeURIComponent(v)}` : ""}`;
};

/** Offer a blob as a file download. */
export function saveBlob(blob: Blob, name: string) {
  const a = document.createElement("a");
  a.href = URL.createObjectURL(blob);
  a.download = name;
  a.click();
  setTimeout(() => URL.revokeObjectURL(a.href), 60_000);
}

/** The name the server gives a file. */
export const nameOf = (disposition: string | null) => {
  const name = disposition?.match(/filename\*=UTF-8''([^;]+)/i)?.[1];
  return name ? decodeURIComponent(name) : "document";
};

/** Without a name it is saved under the one the server gives it. */
export async function download(path: string, name?: string, init?: RequestInit) {
  const res = await apiFetch(path, init);
  if (!res.ok) throw new ApiError(res.status, await res.json().catch(() => null));
  saveBlob(await res.blob(), name ?? nameOf(res.headers.get("content-disposition")));
}
