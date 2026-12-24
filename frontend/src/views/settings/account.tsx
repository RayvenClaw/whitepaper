// Who the account belongs to and how it is protected.
import { useEffect, useState } from "preact/hooks";
import { api, saveBlob } from "../../api";
import { attempt, copyText, errMsg, fmtDateTime, toast } from "../../ui";
import { Card } from "./parts";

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
  /** Where phones connect from outside; null without a port for them. */
  address: string | null;
  /** The server's key, as the app shows it. */
  code: string;
  phones: { id: string; name: string; key: string; created: string; last_used: string; approved: boolean }[];
}
export function ProfilePage() {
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
    <Card title="Profile">
      <form onSubmit={save}>
        <div class="two">
          <label>
            First name
            <input {...bind("first_name")} />
          </label>
          <label>
            Last name
            <input {...bind("last_name")} />
          </label>
        </div>
        <label>
          Email
          <input type="email" {...bind("email")} />
        </label>
        <button class="primary">Save</button>
      </form>
    </Card>
  );
}

export function SecurityPage() {
  const [mfa, setMfa] = useState<boolean | null>(null);
  const reload = () =>
    api<Profile>("/api/profile/")
      .then((p) => setMfa(p.is_mfa_enabled))
      .catch(() => {});
  useEffect(() => {
    void reload();
  }, []);
  return (
    <>
      <PasswordForm />
      <Card
        title={
          <>
            Two-factor authentication
            {mfa !== null && <span class={`badge${mfa ? " ok" : ""}`}>{mfa ? "on" : "off"}</span>}
          </>
        }
      >
        {mfa === null ? (
          <p class="muted">Loading…</p>
        ) : mfa ? (
          <DisableTotp onDone={reload} />
        ) : (
          <EnableTotp onDone={reload} />
        )}
      </Card>
      <Sessions />
      <PhoneList />
    </>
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
    <Card title="Password">
      <form onSubmit={submit} aria-label="Change password">
        <label>
          Current password
          <input type="password" autocomplete="current-password" value={f.current} onInput={on("current")} required />
        </label>
        <label>
          New password (at least 8 characters)
          <input
            type="password"
            autocomplete="new-password"
            minLength={8}
            value={f.next}
            onInput={on("next")}
            required
          />
        </label>
        <label>
          Repeat new password
          <input type="password" autocomplete="new-password" value={f.again} onInput={on("again")} required />
        </label>
        <button class="primary">Change password</button>
      </form>
    </Card>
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
    <Card title="Active sessions">
      <ul class="lines">
        {list.map((s) => (
          <li key={s.id}>
            <span>
              {label(s.user_agent)}
              {s.current && <span class="badge ok">this browser</span>}
              <small>
                {s.ip && `${s.ip} · `}last active {fmtDateTime(s.last_used)}
              </small>
            </span>
            {!s.current && <button onClick={() => revoke(s.id)}>Sign out</button>}
          </li>
        ))}
      </ul>
      {list.length > 1 && <button onClick={others}>Sign out all other sessions</button>}
    </Card>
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
  if (!p) return null;
  const remove = (id: string, name: string) =>
    confirm(`Remove “${name}”? It is shut out at once and has to sign in again.`) &&
    attempt(async () => {
      await api(`/api/profile/phones/${id}/`, { method: "DELETE" });
      toast("Phone removed");
      void load();
    });
  return (
    <Card title="Phones">
      <p class="muted">
        The app and this server know each other’s keys, and only they can read what goes between them. A phone’s key
        never leaves it, so nobody can use its sign-in from elsewhere.{" "}
        {p.address
          ? `Phones connect through ${p.address.replace(/^\w+:\/\//, "")}. To pair one, sign in with the app at the address of this page, then approve it in a terminal on the server.`
          : "There is nothing to set up: sign in with the app at the address of this page."}
      </p>
      <p>
        This server’s key: <code class="key">{p.code}</code>
        <br />
        <small class="muted">If the app asks whether it found the right server, it must show the same.</small>
      </p>
      <ul class="lines">
        {p.phones.map((x) => (
          <li key={x.id}>
            <span>
              {x.name}
              <small>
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
      {!p.phones.length && (
        <p class="muted">No phone yet. One that signed in with an older version is listed once it signs in again.</p>
      )}
    </Card>
  );
}

export function ApiPage() {
  const [tok, setTok] = useState("");
  const gen = () =>
    confirm("This invalidates your existing API tokens (e.g. in phone apps). Continue?") &&
    attempt(async () => setTok(await api<string>("/api/profile/generate_auth_token/", { method: "POST" })));
  return (
    <Card title="API token">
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
    </Card>
  );
}
