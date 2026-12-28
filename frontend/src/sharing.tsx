// Who may see a document: public share links, and permissions for users and groups.
import { useEffect, useState } from "preact/hooks";
import { api, type Doc, type Group, type Page, type ShareLink, type User } from "./api";
import { has } from "./names";
import { prefs } from "./prefs";
import { useOnce } from "./repeat";
import { can, me } from "./session";
import { attempt, copyText, fmtDate, fmtDateTime, Link, Modal, toast } from "./ui";

const linkUrl = (s: ShareLink) => `${location.origin}/share/${s.slug}`;
const expired = (s: ShareLink) => !!s.expiration && new Date(s.expiration) < new Date();

export const SHARE_DAYS: [string, string][] = [
  ["1", "1 day"],
  ["7", "7 days"],
  ["30", "30 days"],
  ["365", "1 year"],
  ["", "No end"],
];
export const SHARE_FILES: ["archive" | "original", string][] = [
  ["archive", "Searchable PDF"],
  ["original", "Original"],
];

/** The share links of one document, or all of them with the document each belongs to. */
export function ShareLinks({ document: doc, filter = "" }: { document?: number; filter?: string }) {
  const [links, setLinks] = useState<ShareLink[]>();
  const [days, setDays] = useState(prefs().shareDays);
  const [version, setVersion] = useState<string>(prefs().shareVersion);
  const [fresh, setFresh] = useState<ShareLink>();
  const load = () =>
    attempt(async () => {
      const r = await api<Page<ShareLink>>(`/api/share_links/${doc ? `?document=${doc}` : ""}`);
      setLinks(r.results);
    });
  useEffect(() => {
    if (can("view_sharelink")) void load();
    else setLinks([]);
  }, [doc]);
  const create = useOnce(() =>
    attempt(async () => {
      const expiration = days ? new Date(Date.now() + Number(days) * 86_400_000).toISOString() : null;
      const json = { document: doc, file_version: version, expiration };
      setFresh(await api<ShareLink>("/api/share_links/", { method: "POST", json }));
      if (can("view_sharelink")) await load();
    }),
  );
  const revoke = (s: ShareLink) =>
    confirm("Revoke this link? It stops working for everyone who has it.") &&
    attempt(async () => {
      await api(`/api/share_links/${s.id}/`, { method: "DELETE" });
      if (fresh?.id === s.id) setFresh(undefined);
      toast("Link revoked");
      await load();
    });
  const rows = links?.filter((s) => has(s.document_title ?? "", filter));
  return (
    <>
      {doc && can("add_sharelink") && (
        <>
          <p class="muted">Anyone with the link can download this document without signing in.</p>
          <div class="row">
            <label>
              Valid for
              <select value={days} onChange={(e) => setDays((e.target as HTMLSelectElement).value)}>
                {SHARE_DAYS.map(([k, l]) => (
                  <option key={k} value={k}>
                    {l}
                  </option>
                ))}
              </select>
            </label>
            <label>
              File
              <select value={version} onChange={(e) => setVersion((e.target as HTMLSelectElement).value)}>
                {SHARE_FILES.map(([k, l]) => (
                  <option key={k} value={k}>
                    {l}
                  </option>
                ))}
              </select>
            </label>
            <button class="primary" onClick={create}>
              Create link
            </button>
          </div>
        </>
      )}
      {fresh && (
        <p class="row">
          <input
            class="share"
            readOnly
            value={linkUrl(fresh)}
            onFocus={(e) => (e.target as HTMLInputElement).select()}
            aria-label="Share link"
          />
          <button onClick={() => copyText(linkUrl(fresh))}>Copy</button>
        </p>
      )}
      {rows && (rows.length > 0 || !doc) && (
        <div class="table">
          <table class={doc ? "" : "stack"}>
            <thead>
              <tr>
                {!doc && <th>Document</th>}
                <th>Created</th>
                <th>Valid until</th>
                <th>
                  <span class="sr">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {rows.map((s) => (
                <tr key={s.id}>
                  {!doc && (
                    <td>
                      <Link href={`/documents/${s.document}`}>{s.document_title ?? `#${s.document}`}</Link>
                    </td>
                  )}
                  <td class="nowrap" data-label="Created">
                    {fmtDate(s.created)}
                  </td>
                  <td class="nowrap" data-label="Valid until">
                    {s.expiration ? fmtDateTime(s.expiration) : "No end"}
                    {expired(s) && <span class="badge">expired</span>}
                  </td>
                  <td class="right">
                    {!expired(s) && <button onClick={() => copyText(linkUrl(s))}>Copy</button>}{" "}
                    {can("delete_sharelink") && (
                      <button class="danger" onClick={() => revoke(s)}>
                        Revoke
                      </button>
                    )}
                  </td>
                </tr>
              ))}
              {!rows.length && (
                <tr>
                  <td colspan={4} class="muted">
                    No share links.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      )}
    </>
  );
}

type Subjects = { users: number[]; groups: number[] };
interface Perms {
  view: Subjects;
  change: Subjects;
}
const nobody = (): Perms => ({ view: { users: [], groups: [] }, change: { users: [], groups: [] } });

/** One document: shows and replaces its permissions. Several: adds to what each of them has. */
export function Permissions({ ids, onClose, onSaved }: { ids: number[]; onClose: () => void; onSaved?: () => void }) {
  const one = ids.length === 1;
  const [perms, setPerms] = useState<Perms | undefined>(one ? undefined : nobody());
  // undefined = leave the owner alone
  const [owner, setOwner] = useState<number | null | undefined>(undefined);
  const [users, setUsers] = useState<User[]>([]);
  const [groups, setGroups] = useState<Group[]>([]);
  const seesUsers = can("view_user") || !!me.value?.user.is_staff;
  useEffect(() => {
    void attempt(async () => {
      setGroups((await api<Page<Group>>("/api/groups/?page_size=1000")).results);
      if (seesUsers) setUsers((await api<Page<User>>("/api/users/?page_size=1000")).results);
      if (!one) return;
      const d = await api<Doc & { permissions: Perms }>(`/api/documents/${ids[0]}/?full_perms=true`);
      setOwner(d.owner);
      setPerms(d.permissions);
    });
  }, []);
  const save = () =>
    attempt(async () => {
      if (one) await api(`/api/documents/${ids[0]}/`, { method: "PATCH", json: { owner, set_permissions: perms } });
      else
        await api("/api/documents/bulk_edit/", {
          method: "POST",
          json: {
            documents: ids,
            method: "set_permissions",
            parameters: { set_permissions: perms, merge: true, ...(owner !== undefined && { owner }) },
          },
        });
      toast("Permissions saved");
      onSaved?.();
      onClose();
    });
  const level = (kind: keyof Subjects, id: number) =>
    perms?.change[kind].includes(id) ? "change" : perms?.view[kind].includes(id) ? "view" : "";
  const setLevel = (kind: keyof Subjects, id: number, l: string) => {
    if (!perms) return;
    const next = structuredClone(perms);
    for (const p of ["view", "change"] as const) next[p][kind] = next[p][kind].filter((x) => x !== id);
    if (l) next.view[kind].push(id);
    if (l === "change") next.change[kind].push(id);
    setPerms(next);
  };
  const row = (kind: keyof Subjects, id: number, name: string) => (
    <tr key={`${kind}${id}`}>
      <td>{name}</td>
      <td class="right">
        <select
          aria-label={`Access for ${name}`}
          value={level(kind, id)}
          onChange={(e) => setLevel(kind, id, (e.target as HTMLSelectElement).value)}
        >
          <option value="">{one ? "No access" : "Unchanged"}</option>
          <option value="view">Can view</option>
          <option value="change">Can view and change</option>
        </select>
      </td>
    </tr>
  );
  const others = users.filter((u) => u.id !== owner && !u.is_superuser);
  return (
    <Modal title={one ? "Permissions" : `Permissions of ${ids.length} documents`} onClose={onClose}>
      {!perms ? (
        <p class="muted">Loading…</p>
      ) : (
        <form
          onSubmit={(e) => {
            e.preventDefault();
            void save();
          }}
        >
          <p class="muted">
            {one
              ? "The owner and superusers always have access. A document without an owner is open to everyone."
              : "Access chosen here is added to what each document already has."}
          </p>
          {seesUsers && (
            <label>
              Owner
              <select
                value={owner === undefined ? "keep" : (owner ?? "")}
                onChange={(e) => {
                  const v = (e.target as HTMLSelectElement).value;
                  setOwner(v === "keep" ? undefined : v ? Number(v) : null);
                }}
              >
                {!one && <option value="keep">Unchanged</option>}
                <option value="">Nobody (open to everyone)</option>
                {users.map((u) => (
                  <option key={u.id} value={u.id}>
                    {u.username}
                  </option>
                ))}
              </select>
            </label>
          )}
          <div class="table">
            <table>
              <tbody>
                {groups.map((g) => row("groups", g.id, `${g.name} (group)`))}
                {others.map((u) => row("users", u.id, u.username))}
                {!groups.length && !others.length && (
                  <tr>
                    <td class="muted">There are no groups or other users to share with.</td>
                  </tr>
                )}
              </tbody>
            </table>
          </div>
          <div class="row">
            <button class="primary">Save</button>
            <button type="button" onClick={onClose}>
              Cancel
            </button>
          </div>
        </form>
      )}
    </Modal>
  );
}
