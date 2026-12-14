import { render } from "preact";
import { useEffect } from "preact/hooks";
import { api, login, setToken, token } from "./api";
import { can, loadEntities, me, savedViews, type Me } from "./session";
import { match, navigate, path } from "./router";
import { Async, Link, Toasts, errMsg, toast } from "./ui";
import "./style.css";


function Login() {
  const onSubmit = async (e: Event) => {
    e.preventDefault();
    const f = new FormData(e.target as HTMLFormElement);
    try { await login(String(f.get("u")), String(f.get("p"))); } catch (err) { toast(errMsg(err), true); }
  };
  return (
    <main class="login">
      <form onSubmit={onSubmit} aria-label="Sign in">
        <h1>whitepaper</h1>
        <label>Username<input name="u" autocomplete="username" autofocus required /></label>
        <label>Password<input name="p" type="password" autocomplete="current-password" required /></label>
        <button class="primary">Sign in</button>
      </form>
    </main>
  );
}

const nav: [string, string, string?][] = [
  ["/dashboard", "Dashboard"], ["/documents", "Documents", "view_document"], ["/upload", "Upload", "add_document"],
  ["/manage", "Manage"], ["/trash", "Trash", "view_document"], ["/tasks", "Tasks"], ["/settings", "Settings"], ["/admin", "Admin", "view_user"],
];

const routes: [string, () => JSX.Element][] = [];
import type { JSX } from "preact";
const A = <P extends object>(load: () => Promise<{ default: (p: P) => JSX.Element }>, props?: P) => <Async load={load} {...(props as P)} />;
const loaders = {
  dashboard: () => import("./views/Dashboard"), documents: () => import("./views/Documents"), doc: () => import("./views/DocDetail"),
  upload: () => import("./views/Upload"), trash: () => import("./views/Trash"), manage: () => import("./views/Manage"), tasks: () => import("./views/Tasks"),
  settings: () => import("./views/Settings"), admin: () => import("./views/Admin"),
};
void routes;

function View() {
  const p = path.value;
  let m: Record<string, string> | null;
  if ((m = match("/documents/:id", p))) return A(loaders.doc, { id: Number(m.id) });
  if (match("/documents", p)) return A(loaders.documents, { path: p });
  if (match("/upload", p)) return A(loaders.upload);
  if (match("/manage", p)) return A(loaders.manage);
  if (match("/trash", p)) return A(loaders.trash);
  if (match("/tasks", p)) return A(loaders.tasks);
  if (match("/settings", p)) return A(loaders.settings);
  if (match("/admin", p)) return A(loaders.admin);
  return A(loaders.dashboard);
}

function Shell() {
  useEffect(() => { if (path.value === "/") navigate("/dashboard", true); }, []);
  const active = path.value.split("?")[0];
  return (
    <div class="shell">
      <aside>
        <Link href="/dashboard" class="brand">whitepaper</Link>
        <nav aria-label="Main">
          {nav.filter(([, , perm]) => !perm || can(perm)).map(([href, label]) => (
            <Link key={href} href={href} class={active.startsWith(href) ? "active" : ""}>{label}</Link>
          ))}
        </nav>
        {savedViews.value.length > 0 && (
          <nav aria-label="Saved views" class="views">
            <small>Saved views</small>
            {savedViews.value.map((v) => <Link key={v.id} href={`/documents?view=${v.id}`} class={path.value === `/documents?view=${v.id}` ? "active" : ""}>{v.name}</Link>)}
          </nav>
        )}
        <div class="who">
          <span>{me.value?.user.username}</span>
          <button onClick={() => { setToken(null); me.value = null; }}>Sign out</button>
        </div>
      </aside>
      <main><View /></main>
    </div>
  );
}

function App() {
  useEffect(() => {
    if (!token.value) { me.value = null; return; }
    api<Me>("/api/ui_settings/").then((m) => { me.value = m; void loadEntities(); }).catch(() => {});
  }, [token.value]);
  return (<>{!token.value ? <Login /> : me.value ? <Shell /> : <p class="muted pad">Loading…</p>}<Toasts /></>);
}

render(<App />, document.getElementById("app")!);
