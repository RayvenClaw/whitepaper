import { type JSX, render } from "preact";
import { useEffect, useState } from "preact/hooks";
import { ApiError, api, authed, login, logout } from "./api";
import { match, mayLeave, navigate, path } from "./router";
import { viewHref } from "./rules";
import { can, loadEntities, type Me, me, queue, savedViews } from "./session";
import { adoptServerTheme, setTheme, type Theme, theme } from "./theme";
import { Async, errMsg, Link, Logo, Toasts, toast } from "./ui";
import { upload, uploads } from "./uploads";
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
  ["/write", "Write", "add_document"],
  ["/manage", "Manage"],
  ["/emergency", "Emergency folder", "view_document"],
  ["/trash", "Trash", "view_document"],
  ["/tasks", "Tasks", "view_paperlesstask"],
  ["/backup", "Backup", "@admin"],
  ["/settings", "Settings"],
  ["/admin", "Users & groups", "view_user"],
  ["/status", "System", "@admin"],
];

const loaders = {
  dashboard: () => import("./views/Dashboard"),
  documents: () => import("./views/Documents"),
  doc: () => import("./views/DocDetail"),
  upload: () => import("./views/Upload"),
  scan: () => import("./views/Scan"),
  import: () => import("./views/Import"),
  write: () => import("./views/Write"),
  emergency: () => import("./views/Emergency"),
  backup: () => import("./views/Backup"),
  trash: () => import("./views/Trash"),
  manage: () => import("./views/Manage"),
  tasks: () => import("./views/Tasks"),
  settings: () => import("./views/Settings"),
  admin: () => import("./views/Admin"),
  status: () => import("./views/Status"),
};
// `key` keeps pages apart: without it the old page would be drawn once more with the new page's properties
const show = <P extends object>(name: keyof typeof loaders, props?: P, key: string = name) => (
  <Async key={key} load={loaders[name] as () => Promise<{ default: (p: P) => JSX.Element }>} {...(props as P)} />
);

function View() {
  const p = path.value;
  const doc = match("/documents/:id", p);
  if (doc) return show("doc", { id: Number(doc.id) }, `doc-${doc.id}`);
  if (match("/documents", p)) return show("documents", { path: p });
  if (match("/upload", p)) return show("upload");
  if (match("/upload/scan", p)) return show("scan");
  if (match("/upload/import", p) && me.value?.user.is_superuser) return show("import");
  if (match("/write", p)) return show("write");
  if (match("/emergency", p)) return show("emergency");
  if (match("/manage", p)) return show("manage");
  if (match("/trash", p)) return show("trash");
  if (match("/tasks", p)) return show("tasks");
  if (match("/settings", p)) return show("settings");
  if (match("/admin", p)) return show("admin");
  if (match("/backup", p)) return show("backup");
  if (match("/status", p)) return show("status");
  return show("dashboard");
}

const NEXT: Record<Theme, Theme> = { system: "light", light: "dark", dark: "system" };
const ICON: Record<Theme, string> = { system: "◐", light: "☀", dark: "☾" };

function Shell() {
  useEffect(() => {
    if (path.value === "/") navigate("/dashboard", true);
  }, []);
  const active = path.value.split("?")[0];
  const [menu, setMenu] = useState(false);
  useEffect(() => setMenu(false), [path.value]);
  const [drag, setDrag] = useState(false);
  // files dropped anywhere are uploaded; the upload page's own drop zone answers first (defaultPrevented)
  useEffect(() => {
    if (!can("add_document")) return;
    const files = (e: DragEvent) => !!e.dataTransfer?.types.includes("Files");
    const over = (e: DragEvent) => {
      if (!files(e)) return;
      setDrag(!e.defaultPrevented);
      e.preventDefault();
    };
    const leave = (e: DragEvent) => e.relatedTarget === null && setDrag(false);
    const drop = (e: DragEvent) => {
      setDrag(false);
      if (e.defaultPrevented || !files(e)) return;
      e.preventDefault();
      const list = [...(e.dataTransfer?.files ?? [])];
      if (!list.length) return;
      void upload(list);
      toast(`Uploading ${list.length === 1 ? list[0].name : `${list.length} files`}`);
    };
    addEventListener("dragover", over);
    addEventListener("dragleave", leave);
    addEventListener("drop", drop);
    return () => {
      removeEventListener("dragover", over);
      removeEventListener("dragleave", leave);
      removeEventListener("drop", drop);
    };
  }, []);
  const page = nav.find(([href]) => active.startsWith(href))?.[1];
  useEffect(() => {
    document.title = page ? `${page} · whitepaper` : "whitepaper";
  }, [active]);
  return (
    <div class="shell">
      {drag && <div class="dropover">Drop to upload</div>}
      <aside class={menu ? "open" : ""}>
        <Link href="/dashboard" class="brand">
          <Logo />
        </Link>
        <button class="menubtn" aria-expanded={menu} onClick={() => setMenu(!menu)}>
          ☰ Menu
        </button>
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
            onClick={() => setTheme(NEXT[theme.value])}
            title={`Theme: ${theme.value} (click to change)`}
            aria-label={`Theme: ${theme.value}. Switch theme`}
          >
            {ICON[theme.value]}
          </button>
          <button
            onClick={() => {
              if (mayLeave()) void logout().then(() => (me.value = null));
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
      queue.value = null;
      uploads.value = [];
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
