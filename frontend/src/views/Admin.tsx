import { useEffect, useState } from "preact/hooks";
import { api, type Group, type Page, type User } from "../api";
import { changes } from "../changes";
import { useOnce } from "../repeat";
import { can, me } from "../session";
import { attempt, errMsg, Head, Modal, toast } from "../ui";

// permission presets for new users (the SPA itself needs view/add_uisettings to work)
const MODELS = ["document", "tag", "correspondent", "documenttype", "storagepath", "savedview", "sharelink", "note"];
const PRESETS: Record<string, { label: string; perms: string[] }> = {
  standard: {
    label: "Standard user (manage own documents)",
    perms: [
      ...MODELS.flatMap((m) => ["view", "add", "change", "delete"].map((a) => `${a}_${m}`)),
      "view_customfield",
      "view_uisettings",
      "add_uisettings",
      "change_uisettings",
      "view_paperlesstask",
      "change_paperlesstask",
    ],
  },
  readonly: {
    label: "Read only",
    perms: [
      ...MODELS.map((m) => `view_${m}`),
      "view_customfield",
      "view_uisettings",
      "add_uisettings",
      "change_uisettings",
    ],
  },
  none: { label: "No permissions (set later)", perms: [] },
};

/** What a permission can be about, as this app names it. (Mail and workflows exist for other clients only.) */
const SUBJECTS: [string, string][] = [
  ["document", "Documents"],
  ["tag", "Tags"],
  ["correspondent", "Correspondents"],
  ["documenttype", "Document types"],
  ["storagepath", "Storage paths"],
  ["customfield", "Custom fields"],
  ["savedview", "Saved views"],
  ["sharelink", "Share links"],
  ["note", "Notes"],
  ["paperlesstask", "Tasks"],
  ["uisettings", "Own settings"],
  ["user", "Users"],
  ["group", "Groups"],
  ["applicationconfiguration", "Configuration"],
];
const ACTIONS = ["view", "add", "change", "delete"];

function PermissionTable({
  value,
  before,
  inherited = [],
  onChange,
}: {
  value: string[];
  /** What the account or group has now: the server accepts that back from everyone, but nothing beyond one's own. */
  before: string[];
  inherited?: string[];
  onChange: (v: string[]) => void;
}) {
  return (
    <div class="table">
      <table class="perms">
        <thead>
          <tr>
            <th>
              <span class="sr">About</span>
            </th>
            {ACTIONS.map((a) => (
              <th key={a}>{a}</th>
            ))}
          </tr>
        </thead>
        <tbody>
          {SUBJECTS.map(([s, label]) => (
            <tr key={s}>
              <td>{label}</td>
              {ACTIONS.map((a) => {
                const p = `${a}_${s}`;
                const viaGroup = inherited.includes(p);
                return (
                  <td key={a}>
                    <input
                      type="checkbox"
                      aria-label={`${a} ${label}`}
                      title={viaGroup ? "Given by a group" : undefined}
                      checked={viaGroup || value.includes(p)}
                      disabled={viaGroup || (!can(p) && !before.includes(p))}
                      onChange={(e) =>
                        onChange((e.target as HTMLInputElement).checked ? [...value, p] : value.filter((x) => x !== p))
                      }
                    />
                  </td>
                );
              })}
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  );
}

export default function Admin() {
  const [users, setUsers] = useState<User[]>([]);
  const [groups, setGroups] = useState<Group[]>([]);
  const [edit, setEdit] = useState<(Partial<User> & { password?: string; preset?: string }) | null>(null);
  const [group, setGroup] = useState<Omit<Group, "id"> & { id?: number }>();
  const load = () => {
    api<Page<User>>("/api/users/?page_size=1000")
      .then((r) => setUsers(r.results))
      .catch((e) => toast(errMsg(e), true));
    api<Page<Group>>("/api/groups/?page_size=1000")
      .then((r) => setGroups(r.results))
      .catch(() => {});
  };
  useEffect(load, []);
  const save = useOnce(async () => {
    if (!edit) return;
    try {
      const { preset: _, inherited_permissions: __, ...body } = edit;
      await api(edit.id ? `/api/users/${edit.id}/` : "/api/users/", {
        method: edit.id ? "PATCH" : "POST",
        // what somebody else changed meanwhile stays
        json: before ? changes<Partial<User>>({ ...before, password: "" } as Partial<User>, body) : body,
      });
      setEdit(null);
      load();
      toast("Saved");
    } catch (e) {
      toast(errMsg(e), true);
    }
  });
  const resetMfa = (u: User) =>
    confirm(`Turn off two-factor authentication for ${u.username}? They can set it up again after signing in.`) &&
    attempt(async () => {
      await api(`/api/users/${u.id}/deactivate_totp/`, { method: "POST" });
      load();
    });
  const del = (u: User) =>
    confirm(`Delete user ${u.username}?`) &&
    attempt(async () => {
      await api(`/api/users/${u.id}/`, { method: "DELETE" });
      load();
    });
  const delGroup = (g: Group) =>
    confirm(`Delete group ${g.name}? Its members lose the permissions they have through it.`) &&
    attempt(async () => {
      await api(`/api/groups/${g.id}/`, { method: "DELETE" });
      load();
    });
  // the server refuses changes to a superuser by anyone who is not one
  const root = !!me.value?.user.is_superuser;
  // … and handing out permissions the account does not have itself
  const grantable = Object.keys(PRESETS).filter((k) => PRESETS[k].perms.every(can));
  const mayTouch = (u: User) => root || !u.is_superuser;
  const before = users.find((u) => u.id === edit?.id);
  const pickPreset = (preset: string) => setEdit({ ...edit, preset, user_permissions: PRESETS[preset].perms });
  const saveGroup = useOnce(() =>
    attempt(async () => {
      if (!group) return;
      await api(group.id ? `/api/groups/${group.id}/` : "/api/groups/", {
        method: group.id ? "PATCH" : "POST",
        json: { name: group.name.trim(), permissions: group.permissions },
      });
      setGroup(undefined);
      load();
      toast("Saved");
    }),
  );
  return (
    <>
      <Head title="Users &amp; groups" />
      <section class="part">
        <header>
          <h2>Users</h2>
          {can("add_user") && (
            <button
              class="primary"
              onClick={() =>
                setEdit({
                  username: "",
                  password: "",
                  is_active: true,
                  groups: [],
                  preset: grantable[0],
                  user_permissions: PRESETS[grantable[0]].perms,
                })
              }
            >
              New user
            </button>
          )}
        </header>
        <div class="table">
          <table class="stack">
            <thead>
              <tr>
                <th>User</th>
                <th>Name</th>
                <th>Role</th>
                <th>
                  <span class="sr">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {users.map((u) => (
                <tr key={u.id}>
                  <td>{u.username}</td>
                  <td data-label="Name">{[u.first_name, u.last_name].filter(Boolean).join(" ")}</td>
                  <td data-label="Role">
                    {u.is_superuser ? "Superuser" : u.is_staff ? "Staff" : "User"}
                    {!u.is_active && <span class="badge">disabled</span>}
                    {u.is_mfa_enabled && <span class="badge ok">2FA</span>}
                  </td>
                  <td class="right">
                    {mayTouch(u) && can("change_user") && (
                      <button onClick={() => setEdit({ ...u, password: "" })}>Edit</button>
                    )}{" "}
                    {u.is_mfa_enabled && root && <button onClick={() => resetMfa(u)}>Reset 2FA</button>}{" "}
                    {mayTouch(u) && can("delete_user") && (
                      <button class="danger" onClick={() => del(u)}>
                        Delete
                      </button>
                    )}
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </section>
      <section class="part">
        <header>
          <h2>Groups</h2>
          {can("add_group") && <button onClick={() => setGroup({ name: "", permissions: [] })}>New group</button>}
        </header>
        <div class="table">
          <table class="stack">
            <thead>
              <tr>
                <th>Group</th>
                <th>Members</th>
                <th>
                  <span class="sr">Actions</span>
                </th>
              </tr>
            </thead>
            <tbody>
              {groups.map((g) => (
                <tr key={g.id}>
                  <td>{g.name}</td>
                  <td data-label="Members">
                    {users
                      .filter((u) => u.groups.includes(g.id))
                      .map((u) => u.username)
                      .join(", ") || <span class="muted">none</span>}
                  </td>
                  <td class="right">
                    {can("change_group") && <button onClick={() => setGroup(g)}>Edit</button>}{" "}
                    {can("delete_group") && (
                      <button class="danger" onClick={() => delGroup(g)}>
                        Delete
                      </button>
                    )}
                  </td>
                </tr>
              ))}
              {!groups.length && (
                <tr>
                  <td colspan={3} class="muted">
                    No groups.
                  </td>
                </tr>
              )}
            </tbody>
          </table>
        </div>
      </section>
      {edit && (
        <Modal title={edit.id ? "Edit user" : "New user"} onClose={() => setEdit(null)}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void save();
            }}
          >
            <label>
              Username
              <input
                value={edit.username ?? ""}
                required
                onInput={(e) => setEdit({ ...edit, username: (e.target as HTMLInputElement).value })}
              />
            </label>
            <label>
              Password{edit.id && " (leave empty to keep)"}
              <input
                type="password"
                autocomplete="new-password"
                value={edit.password ?? ""}
                required={!edit.id}
                onInput={(e) => setEdit({ ...edit, password: (e.target as HTMLInputElement).value })}
              />
            </label>
            <label>
              Permissions
              <select value={edit.preset ?? ""} onChange={(e) => pickPreset((e.target as HTMLSelectElement).value)}>
                {!edit.preset && (
                  <option value="" disabled>
                    {edit.id ? "As they are" : "Chosen below"}
                  </option>
                )}
                {grantable.map((k) => (
                  <option key={k} value={k}>
                    {PRESETS[k].label}
                  </option>
                ))}
              </select>
            </label>
            <details>
              <summary>Individual permissions</summary>
              <PermissionTable
                value={edit.user_permissions ?? []}
                before={before?.user_permissions ?? []}
                inherited={groups.filter((g) => edit.groups?.includes(g.id)).flatMap((g) => g.permissions)}
                onChange={(user_permissions) => setEdit({ ...edit, user_permissions, preset: undefined })}
              />
            </details>
            {groups.length > 0 && (
              <fieldset>
                <legend>Groups</legend>
                {groups.map((g) => {
                  const on = !!edit.groups?.includes(g.id);
                  // whoever is not a superuser can only add to groups they belong to
                  const allowed = root || !!before?.groups.includes(g.id) || !!me.value?.user.groups.includes(g.id);
                  return (
                    <label class="inline" key={g.id}>
                      <input
                        type="checkbox"
                        checked={on}
                        disabled={!allowed}
                        onChange={() =>
                          setEdit({
                            ...edit,
                            groups: on ? edit.groups?.filter((x) => x !== g.id) : [...(edit.groups ?? []), g.id],
                          })
                        }
                      />
                      {g.name}
                    </label>
                  );
                })}
              </fieldset>
            )}
            {root && (
              <label class="inline">
                <input
                  type="checkbox"
                  checked={!!edit.is_superuser}
                  onChange={(e) => setEdit({ ...edit, is_superuser: (e.target as HTMLInputElement).checked })}
                />
                Superuser
              </label>
            )}
            <label class="inline">
              <input
                type="checkbox"
                checked={!!edit.is_active}
                onChange={(e) => setEdit({ ...edit, is_active: (e.target as HTMLInputElement).checked })}
              />
              Active
            </label>
            <div class="row">
              <button class="primary">Save</button>
              <button type="button" onClick={() => setEdit(null)}>
                Cancel
              </button>
            </div>
          </form>
        </Modal>
      )}
      {group && (
        <Modal title={group.id ? "Edit group" : "New group"} onClose={() => setGroup(undefined)}>
          <form
            onSubmit={(e) => {
              e.preventDefault();
              void saveGroup();
            }}
          >
            <label>
              Name
              <input
                type="text"
                value={group.name}
                required
                onInput={(e) => setGroup({ ...group, name: (e.target as HTMLInputElement).value })}
              />
            </label>
            <p class="muted">Every member gets these permissions. Members are chosen when editing a user.</p>
            <PermissionTable
              value={group.permissions}
              before={groups.find((g) => g.id === group.id)?.permissions ?? []}
              onChange={(permissions) => setGroup({ ...group, permissions })}
            />
            <div class="row">
              <button class="primary">Save</button>
              <button type="button" onClick={() => setGroup(undefined)}>
                Cancel
              </button>
            </div>
          </form>
        </Modal>
      )}
    </>
  );
}
