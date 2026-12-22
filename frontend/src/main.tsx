import { type JSX, render } from "preact";
import { useEffect, useState } from "preact/hooks";
import { ApiError, api, authed, login, logout } from "./api";
import { match, navigate, path } from "./router";
import { viewHref } from "./rules";
import { can, loadEntities, type Me, me, savedViews } from "./session";
import { adoptServerTheme, setTheme, type Theme, theme } from "./theme";
import { Async, errMsg, Link, Logo, Toasts, toast } from "./ui";
import "./style.css";

function Login() {
  const [needCode, setNeedCode] = useState(false);
  const [busy, setBusy] = useState(false);
  const onSubmit = async (e: Event) => {
    e.preventDefault();
    const f = new FormData(e.target as HTMLFormElement);
    setBusy(true);
    try {
      await login(String(f.get("u")), String(f.get("p")), f.get("c") ? String(f.get("c")) : undefined);
    } catch (err) {
      const msg = errMsg(err);
      // the server asks for the second factor after a correct password
      if (err instanceof ApiError && /MFA code is required/i.test(msg)) setNeedCode(true);
      else toast(msg.replace(/^non_field_errors: /, ""), true);
    } finally {
      setBusy(false);
    }
  };
  return (
    <main class="login">
      <form onSubmit={onSubmit} aria-label="Sign in">
        <h1>
          <Logo />
        </h1>
        <label>
          Username
          <input name="u" autocomplete="username" autofocus={!needCode} required readOnly={needCode} />
        </label>
        <label>
          Password
          <input name="p" type="password" autocomplete="current-password" required readOnly={needCode} />
        </label>
        {needCode && (
          <label>
            Authentication code
            <input
              name="c"
              inputMode="numeric"
              autocomplete="one-time-code"
              autofocus
              required
              placeholder="123456 or a recovery code"
            />
          </label>
        )}
        <button class="primary" disabled={busy}>
          {needCode ? "Verify" : "Sign in"}
        </button>
        {needCode && (
          <button type="button" onClick={() => setNeedCode(false)}>
            Back
          </button>
        )}
      </form>
    </main>
  );
}

const nav: [string, string, string?][] = [
  ["/dashboard", "Dashboard"],
  ["/documents", "Documents", "view_document"],
  ["/upload", "Upload", "add_document"],
  ["/manage", "Manage"],
  ["/trash", "Trash", "view_document"],
  ["/tasks", "Tasks", "view_paperlesstask"],
  ["/backup", "Backup", "@admin"],
  ["/settings", "Settings"],
  ["/admin", "Users & groups", "view_user"],
];

const A = <P extends object>(load: () => Promise<{ default: (p: P) => JSX.Element }>, props?: P) => (
  <Async load={load} {...(props as P)} />
);
const loaders = {
  dashboard: () => import("./views/Dashboard"),
  documents: () => import("./views/Documents"),
  doc: () => import("./views/DocDetail"),
  upload: () => import("./views/Upload"),
  backup: () => import("./views/Backup"),
  trash: () => import("./views/Trash"),
  manage: () => import("./views/Manage"),
  tasks: () => import("./views/Tasks"),
  settings: () => import("./views/Settings"),
  admin: () => import("./views/Admin"),
};

function View() {
  const p = path.value;
  const doc = match("/documents/:id", p);
  if (doc) return A(loaders.doc, { id: Number(doc.id) });
  if (match("/documents", p)) return A(loaders.documents, { path: p });
  if (match("/upload", p)) return A(loaders.upload);
  if (match("/manage", p)) return A(loaders.manage);
  if (match("/trash", p)) return A(loaders.trash);
  if (match("/tasks", p)) return A(loaders.tasks);
  if (match("/settings", p)) return A(loaders.settings);
  if (match("/admin", p)) return A(loaders.admin);
  if (match("/backup", p)) return A(loaders.backup);
  return A(loaders.dashboard);
}

const NEXT: Record<Theme, Theme> = { system: "light", light: "dark", dark: "system" };
const ICON: Record<Theme, string> = { system: "◐", light: "☀", dark: "☾" };

function Shell() {
  useEffect(() => {
    if (path.value === "/") navigate("/dashboard", true);
  }, []);
  const active = path.value.split("?")[0];
  const page = nav.find(([href]) => active.startsWith(href))?.[1];
  useEffect(() => {
    document.title = page ? `${page} · whitepaper` : "whitepaper";
  }, [active]);
  return (
    <div class="shell">
      <aside>
        <Link href="/dashboard" class="brand">
          <Logo />
        </Link>
        <nav aria-label="Main">
          {nav
            .filter(([, , perm]) => !perm || (perm === "@admin" ? !!me.value?.user.is_superuser : can(perm)))
            .map(([href, label]) => (
              <Link key={href} href={href} current={active.startsWith(href)}>
                {label}
              </Link>
            ))}
        </nav>
        {savedViews.value.length > 0 && (
          <nav aria-label="Saved views" class="views">
            <small>Saved views</small>
            {savedViews.value.map((v) => (
              <Link key={v.id} href={viewHref(v)} current={path.value === viewHref(v)}>
                {v.name}
              </Link>
            ))}
          </nav>
        )}
        <div class="who">
          <span>{me.value?.user.username}</span>
          <button
            class="themebtn"
            onClick={() => setTheme(NEXT[theme.value], me.value?.settings)}
            title={`Theme: ${theme.value} (click to change)`}
            aria-label={`Theme: ${theme.value}. Switch theme`}
          >
            {ICON[theme.value]}
          </button>
          <button
            onClick={() => {
              void logout().then(() => (me.value = null));
            }}
          >
            Sign out
          </button>
        </div>
      </aside>
      <main>
        <View />
      </main>
    </div>
  );
}

function App() {
  const [failed, setFailed] = useState("");
  // who am I? (the session cookie is HttpOnly, so ask the server)
  const load = () => {
    setFailed("");
    api<Me>("/api/ui_settings/")
      .then((m) => {
        me.value = m;
        authed.value = true;
        adoptServerTheme(m.settings);
        void loadEntities();
      })
      .catch((e) => {
        if (e instanceof ApiError && e.status === 401) authed.value = false;
        else setFailed(errMsg(e));
      });
  };
  useEffect(load, []);
  useEffect(() => {
    if (authed.value && !me.value) load();
    if (authed.value === false) {
      me.value = null;
      document.title = "whitepaper";
    }
  }, [authed.value]);
  let page = <p class="muted pad">Loading…</p>;
  if (authed.value === false) page = <Login />;
  else if (me.value) page = <Shell />;
  // e.g. the server is down, or the account may not read its own settings
  else if (failed)
    page = (
      <main class="login">
        <form onSubmit={(e) => e.preventDefault()}>
          <h1>
            <Logo />
          </h1>
          <p class="err" role="alert">
            Could not load your account: {failed}
          </p>
          <button type="button" class="primary" onClick={load}>
            Try again
          </button>
          <button type="button" onClick={() => void logout()}>
            Sign out
          </button>
        </form>
      </main>
    );
  return (
    <>
      {page}
      <Toasts />
    </>
  );
}

render(<App />, document.getElementById("app")!);
