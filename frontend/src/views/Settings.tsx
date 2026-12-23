import { useEffect, useState } from "preact/hooks";
import { AboutFields } from "../about";
import { api, saveBlob } from "../api";
import { type Column, prefs, type Section, setPrefs } from "../prefs";
import { customFields } from "../session";
import { setTheme, type Theme, theme } from "../theme";
import { attempt, copyText, errMsg, fmtDateTime, toast } from "../ui";

interface Profile {
  email: string;
  first_name: string;
  last_name: string;
  is_mfa_enabled: boolean;
}
interface Session {
  id: string;
  created: string;
  last_used: string;
  user_agent: string;
  ip: string;
  current: boolean;
}
interface Phones {
  /** Where paired phones connect; null without an mTLS port. */
  address: string | null;
  key: string | null;
  phones: { id: string; name: string; key: string; created: string; last_used: string; approved: boolean }[];
}
type Tab = "profile" | "documents" | "security" | "appearance" | "api";
const TABS: [Tab, string][] = [
  ["profile", "Profile"],
  ["documents", "Documents"],
  ["security", "Security"],
  ["appearance", "Appearance"],
  ["api", "API access"],
];

export default function Settings() {
  const [tab, setTab] = useState<Tab>("profile");
  return (
    <>
      <h1>Settings</h1>
      <div class="tabs settings-tabs" role="tablist">
        {TABS.map(([k, l]) => (
          <button key={k} role="tab" aria-selected={tab === k} class={tab === k ? "on" : ""} onClick={() => setTab(k)}>
            {l}
          </button>
        ))}
      </div>
      {tab === "profile" && <ProfileTab />}
      {tab === "documents" && <DocumentsTab />}
      {tab === "security" && <SecurityTab />}
      {tab === "appearance" && <AppearanceTab />}
      {tab === "api" && <ApiTab />}
    </>
  );
}

function ProfileTab() {
  const [p, setP] = useState<Profile>({ email: "", first_name: "", last_name: "", is_mfa_enabled: false });
  useEffect(() => {
    api<Profile>("/api/profile/")
      .then(setP)
      .catch(() => {});
  }, []);
  const save = async (e: Event) => {
    e.preventDefault();
    try {
      await api("/api/profile/", {
        method: "PATCH",
        json: { email: p.email, first_name: p.first_name, last_name: p.last_name },
      });
      toast("Saved");
    } catch (err) {
      toast(errMsg(err), true);
    }
  };
  const bind = (k: "first_name" | "last_name" | "email") => ({
    value: p[k],
    onInput: (e: Event) => setP({ ...p, [k]: (e.target as HTMLInputElement).value }),
  });
  return (
    <form onSubmit={save} class="narrow">
      <label>
        First name
        <input {...bind("first_name")} />
      </label>
      <label>
        Last name
        <input {...bind("last_name")} />
      </label>
      <label>
        Email
        <input type="email" {...bind("email")} />
      </label>
      <button class="primary">Save</button>
    </form>
  );
}

function SecurityTab() {
  const [mfa, setMfa] = useState<boolean | null>(null);
  const reload = () =>
    api<Profile>("/api/profile/")
      .then((p) => setMfa(p.is_mfa_enabled))
      .catch(() => {});
  useEffect(() => {
    void reload();
  }, []);
  return (
    <div class="narrow">
      <PasswordForm />
      <h2>
        Two-factor authentication {mfa !== null && <span class={`badge${mfa ? " ok" : ""}`}>{mfa ? "on" : "off"}</span>}
      </h2>
      {mfa === null ? (
        <p class="muted">Loading…</p>
      ) : mfa ? (
        <DisableTotp onDone={reload} />
      ) : (
        <EnableTotp onDone={reload} />
      )}
      <Sessions />
      <PhoneList />
    </div>
  );
}

function PasswordForm() {
  const [f, setF] = useState({ current: "", next: "", again: "" });
  const submit = async (e: Event) => {
    e.preventDefault();
    if (f.next !== f.again) return toast("The new passwords do not match", true);
    try {
      await api("/api/profile/", { method: "PATCH", json: { password: f.next, current_password: f.current } });
      setF({ current: "", next: "", again: "" });
      toast("Password changed. Other browsers were signed out.");
    } catch (err) {
      toast(errMsg(err), true);
    }
  };
  const on = (k: keyof typeof f) => (e: Event) => setF({ ...f, [k]: (e.target as HTMLInputElement).value });
  return (
    <form onSubmit={submit} aria-label="Change password">
      <h2>Password</h2>
      <label>
        Current password
        <input type="password" autocomplete="current-password" value={f.current} onInput={on("current")} required />
      </label>
      <label>
        New password (at least 8 characters)
        <input type="password" autocomplete="new-password" minLength={8} value={f.next} onInput={on("next")} required />
      </label>
      <label>
        Repeat new password
        <input type="password" autocomplete="new-password" value={f.again} onInput={on("again")} required />
      </label>
      <button class="primary">Change password</button>
    </form>
  );
}

function EnableTotp({ onDone }: { onDone: () => void }) {
  const [setup, setSetup] = useState<{ secret: string; qr_svg: string } | null>(null);
  const [code, setCode] = useState("");
  const [codes, setCodes] = useState<string[] | null>(null);
  const begin = () =>
    api<{ secret: string; qr_svg: string }>("/api/profile/totp/")
      .then(setSetup)
      .catch((e) => toast(errMsg(e), true));
  const verify = async (e: Event) => {
    e.preventDefault();
    try {
      const r = await api<{ success: boolean; recovery_codes: string[] | null }>("/api/profile/totp/", {
        method: "POST",
        json: { secret: setup!.secret, code },
      });
      if (!r.success) return toast("That code is not valid. Check the time on your phone and try again.", true);
      setCodes(r.recovery_codes);
    } catch (err) {
      toast(errMsg(err), true);
    }
  };
  if (codes) {
    return (
      <div>
        <p class="note-box">
          <b>Save these recovery codes now.</b> Each works once if you lose your authenticator. They will not be shown
          again.
        </p>
        <ul class="codes">
          {codes.map((c) => (
            <li key={c}>{c}</li>
          ))}
        </ul>
        <div class="row">
          <button onClick={() => copyText(codes.join("\n"))}>Copy</button>
          <button
            onClick={() =>
              saveBlob(new Blob([`${codes.join("\n")}\n`], { type: "text/plain" }), "whitepaper-recovery-codes.txt")
            }
          >
            Download
          </button>
          <button
            class="primary"
            onClick={() => {
              setCodes(null);
              setSetup(null);
              onDone();
            }}
          >
            I saved them
          </button>
        </div>
      </div>
    );
  }
  if (!setup)
    return (
      <>
        <p class="muted">
          Protect your account with a code from an authenticator app (Aegis, 2FAS, Google Authenticator, …).
        </p>
        <button onClick={begin}>Set up two-factor authentication</button>
      </>
    );
  return (
    <form onSubmit={verify}>
      <p>1. Scan this QR code with your authenticator app.</p>
      <div class="qr" role="img" aria-label="TOTP QR code" dangerouslySetInnerHTML={{ __html: setup.qr_svg }} />
      <p class="muted">
        Cannot scan? Enter this key manually: <code>{setup.secret}</code>
      </p>
      <label>
        2. Enter the 6-digit code it shows
        <input
          inputMode="numeric"
          autocomplete="one-time-code"
          value={code}
          onInput={(e) => setCode((e.target as HTMLInputElement).value)}
          required
          autofocus
        />
      </label>
      <div class="row">
        <button class="primary">Turn on</button>
        <button type="button" onClick={() => setSetup(null)}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function DisableTotp({ onDone }: { onDone: () => void }) {
  const [open, setOpen] = useState(false);
  const [pw, setPw] = useState("");
  const off = async (e: Event) => {
    e.preventDefault();
    try {
      await api("/api/profile/totp/", { method: "DELETE", json: { password: pw } });
      toast("Two-factor authentication turned off");
      setPw("");
      setOpen(false);
      onDone();
    } catch (err) {
      toast(errMsg(err), true);
    }
  };
  if (!open)
    return (
      <>
        <p class="muted">Signing in requires a code from your authenticator app (or a recovery code).</p>
        <button class="danger" onClick={() => setOpen(true)}>
          Turn off…
        </button>
      </>
    );
  return (
    <form onSubmit={off}>
      <label>
        Confirm with your password
        <input
          type="password"
          autocomplete="current-password"
          value={pw}
          onInput={(e) => setPw((e.target as HTMLInputElement).value)}
          required
          autofocus
        />
      </label>
      <div class="row">
        <button class="danger">Turn off two-factor authentication</button>
        <button type="button" onClick={() => setOpen(false)}>
          Cancel
        </button>
      </div>
    </form>
  );
}

function Sessions() {
  const [list, setList] = useState<Session[]>([]);
  const load = () =>
    api<Session[]>("/api/profile/sessions/")
      .then(setList)
      .catch(() => {});
  useEffect(() => {
    void load();
  }, []);
  const revoke = (id: string) =>
    attempt(async () => {
      await api(`/api/profile/sessions/${id}/`, { method: "DELETE" });
      void load();
    });
  const others = () =>
    attempt(async () => {
      await api("/api/profile/sessions/", { method: "DELETE" });
      toast("Signed out everywhere else");
      void load();
    });
  const label = (ua: string) =>
    (/Firefox/.test(ua)
      ? "Firefox"
      : /Edg\//.test(ua)
        ? "Edge"
        : /Chrome/.test(ua)
          ? "Chrome"
          : /Safari/.test(ua)
            ? "Safari"
            : ua
              ? ua.slice(0, 40)
              : "Unknown browser") + (/Mobile|Android|iPhone/.test(ua) ? " (mobile)" : "");
  return (
    <>
      <h2>Active sessions</h2>
      <ul class="sessions">
        {list.map((s) => (
          <li key={s.id} class="row">
            <span style="flex:1">
              {label(s.user_agent)}
              {s.current && <span class="badge ok">this browser</span>}
              <br />
              <small class="muted">
                {s.ip && `${s.ip} · `}last active {fmtDateTime(s.last_used)}
              </small>
            </span>
            {!s.current && <button onClick={() => revoke(s.id)}>Sign out</button>}
          </li>
        ))}
      </ul>
      {list.length > 1 && <button onClick={others}>Sign out all other sessions</button>}
    </>
  );
}

function PhoneList() {
  const [p, setP] = useState<Phones | null>(null);
  const load = () =>
    api<Phones>("/api/profile/phones/")
      .then(setP)
      .catch(() => {});
  useEffect(() => {
    void load();
  }, []);
  if (!p?.address && !p?.phones.length) return null;
  const remove = (id: string, name: string) =>
    confirm(`Remove “${name}”? It is shut out at once and has to sign in again from inside your network.`) &&
    attempt(async () => {
      await api(`/api/profile/phones/${id}/`, { method: "DELETE" });
      toast("Phone removed");
      void load();
    });
  return (
    <>
      <h2>Paired phones</h2>
      <p class="muted">
        {p.address ? (
          <>
            These phones connect through {p.address.replace("https://", "")} with a key that never leaves them. To pair
            one, sign in with the app at the address of this page, then approve it in a terminal on the server.
          </>
        ) : (
          "The port for paired phones is switched off."
        )}
      </p>
      <ul class="sessions">
        {p.phones.map((x) => (
          <li key={x.id} class="row">
            <span style="flex:1">
              {x.name}
              <br />
              <small class="muted">
                {x.approved
                  ? `paired ${fmtDateTime(x.created)} · last active ${fmtDateTime(x.last_used)} · `
                  : "waits: run “whitepaper phone approve” with its code on the server · "}
                key {x.key.slice(0, 16)}…
              </small>
            </span>
            <button onClick={() => remove(x.id, x.name)}>Remove</button>
          </li>
        ))}
      </ul>
      {p.address && !p.phones.length && <p>No phone is paired yet.</p>}
    </>
  );
}

function AppearanceTab() {
  const opts: [Theme, string][] = [
    ["system", "System"],
    ["light", "Light"],
    ["dark", "Dark"],
  ];
  return (
    <div class="narrow">
      <h2>Theme</h2>
      <div class="seg" role="group" aria-label="Theme">
        {opts.map(([k, l]) => (
          <button key={k} aria-pressed={theme.value === k} onClick={() => setTheme(k)}>
            {l}
          </button>
        ))}
      </div>
      <p class="muted">“System” follows your device. The choice is remembered for your account.</p>
    </div>
  );
}

const COLUMNS: [Column, string][] = [
  ["preview", "Preview"],
  ["correspondent", "Correspondent"],
  ["type", "Type"],
  ["tags", "Tags"],
];
const SECTIONS: [Section, string][] = [
  ["deadlines", "Deadlines"],
  ["inbox", "Inbox"],
  ["views", "Saved views"],
  ["types", "Document types and files"],
  ["recent", "Recently added"],
];
const ORDERS: [string, string][] = [
  ["", "Date, newest first"],
  ["created", "Date, oldest first"],
  ["-added", "Added, newest first"],
  ["title", "Title, A to Z"],
  ["correspondent__name", "Correspondent, A to Z"],
];

function DocumentsTab() {
  const p = prefs();
  const set = (patch: Parameters<typeof setPrefs>[0]) => attempt(() => setPrefs(patch));
  /** Boxes for what is shown; what is kept is what is hidden, so that new things show up. */
  const boxes = <T extends string>(all: [T, string][], hidden: T[], on: (h: T[]) => void) => (
    <div class="boxes">
      {all.map(([k, l]) => (
        <label key={k} class="inline">
          <input
            type="checkbox"
            checked={!hidden.includes(k)}
            onChange={(e) => on(e.currentTarget.checked ? hidden.filter((x) => x !== k) : [...hidden, k])}
          />
          {l}
        </label>
      ))}
    </div>
  );
  const dates = customFields.value.filter((f) => f.data_type === "date");
  return (
    <div class="narrow">
      <h2>New documents get</h2>
      <AboutFields about={p.upload} withDate={false} onChange={(upload) => set({ upload })} />
      <p class="muted">For uploads, scans, memos and letters from this web interface. You can change it each time.</p>

      <h2>Checking the inbox</h2>
      <label class="inline">
        <input
          type="checkbox"
          checked={p.saveReviews}
          onChange={(e) => set({ saveReviews: e.currentTarget.checked })}
        />
        Saving a document takes it out of the inbox
      </label>

      <h2>Deadlines</h2>
      <label>
        Custom field that says until when something has to be done
        <select
          value={p.deadlineField ?? ""}
          onChange={(e) => set({ deadlineField: Number(e.currentTarget.value) || null })}
        >
          <option value="">None</option>
          {dates.map((f) => (
            <option key={f.id} value={f.id}>
              {f.name}
            </option>
          ))}
        </select>
      </label>
      {!dates.length && <p class="muted">Create a custom field of the type date under Manage first, e.g. “Due”.</p>}

      <h2>Lists</h2>
      <p class="muted">Columns of the document list</p>
      {boxes(COLUMNS, p.hiddenColumns, (hiddenColumns) => set({ hiddenColumns }))}
      <label>
        Order of the document list
        <select value={p.ordering} onChange={(e) => set({ ordering: e.currentTarget.value })}>
          {ORDERS.map(([k, l]) => (
            <option key={k} value={k}>
              {l}
            </option>
          ))}
        </select>
      </label>
      <label>
        Order of tags, correspondents and types
        <select value={p.byUse ? "use" : "name"} onChange={(e) => set({ byUse: e.currentTarget.value === "use" })}>
          <option value="name">By name</option>
          <option value="use">Most used first</option>
        </select>
      </label>

      <h2>Dashboard</h2>
      {boxes(SECTIONS, p.hiddenSections, (hiddenSections) => set({ hiddenSections }))}
    </div>
  );
}

function ApiTab() {
  const [tok, setTok] = useState("");
  const gen = () =>
    confirm("This invalidates your existing API tokens (e.g. in phone apps). Continue?") &&
    attempt(async () => setTok(await api<string>("/api/profile/generate_auth_token/", { method: "POST" })));
  return (
    <div class="narrow">
      <h2>API token</h2>
      <p class="muted">
        Use this token in mobile apps and scripts (<code>Authorization: Token …</code>). With two-factor authentication
        on, apps can sign in with their code via <code>/api/token/</code>.
      </p>
      <button onClick={gen}>Generate new token</button>
      {tok && (
        <p class="row">
          <input readOnly value={tok} aria-label="API token" onFocus={(e) => (e.target as HTMLInputElement).select()} />
          <button onClick={() => copyText(tok)}>Copy</button>
        </p>
      )}
    </div>
  );
}
