import { useEffect, useState } from "preact/hooks";
import { api, type Page, type User } from "../api";
import { can, me } from "../session";
import { attempt, errMsg, Modal, toast } from "../ui";

interface Group {
  id: number;
  name: string;
}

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

export default function Admin() {
  const [users, setUsers] = useState<User[]>([]);
  const [groups, setGroups] = useState<Group[]>([]);
  const [edit, setEdit] = useState<(Partial<User> & { password?: string; preset?: string }) | null>(null);
  const load = () => {
    api<Page<User>>("/api/users/")
      .then((r) => setUsers(r.results))
      .catch((e) => toast(errMsg(e), true));
    api<Page<Group>>("/api/groups/")
      .then((r) => setGroups(r.results))
      .catch(() => {});
  };
  useEffect(load, []);
  const save = async () => {
    if (!edit) return;
    try {
      const { preset, ...body } = edit;
      await api(edit.id ? `/api/users/${edit.id}/` : "/api/users/", {
        method: edit.id ? "PATCH" : "POST",
        json: edit.id || !preset ? body : { ...body, user_permissions: PRESETS[preset].perms },
      });
      setEdit(null);
      load();
    } catch (e) {
      toast(errMsg(e), true);
    }
  };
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
  const addGroup = async () => {
    const name = prompt("Group name");
    if (name) {
      try {
        await api("/api/groups/", { method: "POST", json: { name } });
        load();
      } catch (e) {
        toast(errMsg(e), true);
      }
    }
  };
  return (
    <>
      <h1>Users &amp; groups</h1>
      <div class="row">
        {can("add_user") && (
          <button
            class="primary"
            onClick={() => setEdit({ username: "", password: "", is_active: true, preset: grantable[0] })}
          >
            New user
          </button>
        )}
        {can("add_group") && <button onClick={addGroup}>New group</button>}
      </div>
      <div class="table">
        <table>
          <thead>
            <tr>
              <th>User</th>
              <th>Name</th>
              <th>Role</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {users.map((u) => (
              <tr key={u.id}>
                <td>{u.username}</td>
                <td>
                  {u.first_name} {u.last_name}
                </td>
                <td>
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
      <h2>Groups</h2>
      <div class="table">
        <table>
          <thead>
            <tr>
              <th>Group</th>
              <th></th>
            </tr>
          </thead>
          <tbody>
            {groups.map((g) => (
              <tr key={g.id}>
                <td>{g.name}</td>
                <td class="right">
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
                <td colspan={2} class="muted">
                  No groups.
                </td>
              </tr>
            )}
          </tbody>
        </table>
      </div>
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
            {!edit.id && (
              <label>
                Permissions
                <select
                  value={edit.preset}
                  onChange={(e) => setEdit({ ...edit, preset: (e.target as HTMLSelectElement).value })}
                >
                  {grantable.map((k) => (
                    <option key={k} value={k}>
                      {PRESETS[k].label}
                    </option>
                  ))}
                </select>
              </label>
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
    </>
  );
}
