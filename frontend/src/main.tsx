import { type JSX, render } from "preact";
import { useEffect, useState } from "preact/hooks";
import { ApiError, api, authed, login, logout } from "./api";
import { leaveDrafts } from "./drafts";
import { Icon, type IconName } from "./icons";
import { GO, shown, useKeys } from "./keys";
import { activeKey, type Entry, groups, menuViews, recount, SETTINGS, startHref } from "./menu";
import { prefs } from "./prefs";
import { match, mayLeave, navigate, path } from "./router";
import { viewHref } from "./rules";
import {
  appName,
  can,
  forgetEntities,
  loadEntities,
  loadViews,
  type Me,
  me,
  queue,
  savedViews,
  waiting,
} from "./session";
import { adoptServerTheme, applyAppearance, setAppearance, setTheme, type Theme, theme } from "./theme";
import { Async, attempt, errMsg, Link, Logo, Toasts, toast } from "./ui";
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
      else toast(msg, true);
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

const Finder = () => import("./views/Finder");
const KeyHelp = () => import("./views/KeyHelp");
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
  const part = (name: "manage" | "settings" | "backup") => match(`/${name}`, p) ?? match(`/${name}/:part`, p);
  const manage = part("manage");
  if (manage) return show("manage", manage);
  const settings = part("settings");
  if (settings) return show("settings", settings);
  const backup = part("backup");
  if (backup) return show("backup", backup);
  if (match("/trash", p)) return show("trash");
  if (match("/tasks", p)) return show("tasks");
  if (match("/admin", p)) return show("admin");
  if (match("/status", p)) return show("status");
  return show("dashboard");
}

const NEXT: Record<Theme, Theme> = { system: "light", light: "dark", dark: "system" };
const THEME_ICON: Record<Theme, IconName> = { system: "system_theme", light: "light", dark: "dark" };

/** One line of the menu. As icons only, its name shows on pointing at it and is read out all the same. */
function MenuLink({
  e,
  active,
  count,
  bad,
}: {
  e: Omit<Entry, "perm">;
  active: string;
  count?: number;
  bad?: boolean;
}) {
  return (
    <Link href={e.href} current={active === e.key} title={prefs().appearance.menu === "icons" ? e.label : undefined}>
      <Icon name={e.icon} />
      <span class="name">{e.label}</span>
      {!!count && (
        <span class={`count${bad ? " bad" : ""}`}>
          {count > 999 ? "999+" : count}
          <span class="sr">{bad ? " failed" : " waiting"}</span>
        </span>
      )}
    </Link>
  );
}

function Menu({ active }: { active: string }) {
  const p = prefs();
  const views = menuViews();
  const counts: Record<string, number | undefined> = p.menuCounts ? { ...waiting.value } : {};
  return (
    <>
      <nav aria-label="Main">
        {groups(p).map(({ title, entries }) => {
          const shown = entries.filter((e) => !p.hiddenMenu.includes(e.key));
          return (
            shown.length > 0 && (
              <div class="group" key={title}>
                {title && <small>{title}</small>}
                {shown.map((e) => (
                  <MenuLink key={e.key} e={e} active={active} count={counts[e.key]} bad={e.key !== "inbox"} />
                ))}
              </div>
            )
          );
        })}
      </nav>
      {views.length > 0 && (
        <nav aria-label="Saved views" class="views group">
          <small>Saved views</small>
          {views.map((v) => {
            const key = `view:${v.id}`;
            return <MenuLink key={key} e={{ key, href: viewHref(v), label: v.name, icon: "view" }} active={active} />;
          })}
        </nav>
      )}
    </>
  );
}

function Shell() {
  useEffect(() => {
    if (path.value !== "/") return;
    // a saved view as the first page is known only once the views are
    if (prefs().start.startsWith("view:"))
      void loadViews().then(() => path.value === "/" && navigate(startHref(), true));
    else navigate(startHref(), true);
  }, [path.value]);
  const active = activeKey(path.value);
  const [menu, setMenu] = useState(false);
  useEffect(() => {
    setMenu(false);
    recount();
  }, [path.value]);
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
  const page =
    savedViews.value.find((v) => `view:${v.id}` === active)?.name ??
    [...groups().flatMap((g) => g.entries), SETTINGS].find((e) => e.key === active)?.label;
  const name = appName();
  // a document's page puts its own title there once it is loaded
  useEffect(() => {
    document.title = page ? `${page} · ${name}` : name;
  }, [path.value, page, name]);
  const icons = prefs().appearance.menu === "icons";
  const [over, setOver] = useState<"find" | "keys" | null>(null);
  const close = () => setOver(null);
  useKeys({
    "mod+k": () => setOver("find"),
    "/": () => {
      const field = document.querySelector<HTMLInputElement>("main [role=search] input");
      if (field) field.select();
      else setOver("find");
    },
    "?": () => setOver("keys"),
    ...Object.fromEntries(GO.map(([k, href]) => [`g ${k}`, () => navigate(href)])),
  });
  return (
    <div class="shell">
      {over === "find" && <Async load={Finder} onClose={close} />}
      {over === "keys" && <Async load={KeyHelp} onClose={close} />}
      {drag && <div class="dropover">Drop to upload</div>}
      <aside class={menu ? "open" : ""}>
        <div class="top">
          <Link href={startHref()} class="brand" title={icons ? name : undefined}>
            <Logo />
          </Link>
          <button class="menubtn" aria-expanded={menu} onClick={() => setMenu(!menu)}>
            <Icon name={menu ? "close" : "menu"} /> Menu
          </button>
        </div>
        <button class="findbtn" title={icons ? "Find" : undefined} onClick={() => setOver("find")}>
          <Icon name="search" />
          <span class="name">Find…</span>
          <span class="name keys" aria-hidden="true">
            {shown("mod+k").map((k) => (
              <kbd key={k}>{k}</kbd>
            ))}
          </span>
        </button>
        <Menu active={active} />
        <div class="foot">
          <nav aria-label="Settings">
            <MenuLink e={SETTINGS} active={active} />
          </nav>
          <div class="who">
            <span title={me.value?.user.username}>{me.value?.user.username}</span>
            <button
              class="foldbtn"
              aria-pressed={icons}
              title={icons ? "Show the menu with names" : "Show the menu as icons only"}
              aria-label="Menu as icons only"
              onClick={() => void attempt(() => setAppearance({ menu: icons ? "full" : "icons" }))}
            >
              <Icon name="sidebar" />
            </button>
            <button
              class="themebtn"
              onClick={() => setTheme(NEXT[theme.value])}
              title={`Theme: ${theme.value} (click to change)`}
              aria-label={`Theme: ${theme.value}. Switch theme`}
            >
              <Icon name={THEME_ICON[theme.value]} />
            </button>
            <button
              class="outbtn"
              title="Sign out"
              onClick={() => {
                if (mayLeave() && leaveDrafts(confirm)) void logout().then(() => (me.value = null));
              }}
            >
              <Icon name="out" />
              <span class="name">Sign out</span>
            </button>
          </div>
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
  useEffect(applyAppearance, [me.value]);
  useEffect(() => {
    if (authed.value && !me.value) load();
    if (authed.value === false) {
      me.value = null;
      queue.value = null;
      waiting.value = {};
      forgetEntities();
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
