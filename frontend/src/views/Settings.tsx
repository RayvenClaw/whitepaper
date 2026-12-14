import { useEffect, useState } from "preact/hooks";
import { api } from "../api";
import { errMsg, toast } from "../ui";

interface Profile { email: string; first_name: string; last_name: string }

export default function Settings() {
  const [p, setP] = useState<Profile>({ email: "", first_name: "", last_name: "" });
  const [pw, setPw] = useState("");
  const [tok, setTok] = useState("");
  useEffect(() => { api<Profile>("/api/profile/").then(setP).catch(() => {}); }, []);
  const save = async (e: Event) => {
    e.preventDefault();
    try { await api("/api/profile/", { method: "PATCH", json: { ...p, ...(pw ? { password: pw } : {}) } }); setPw(""); toast("Saved"); } catch (err) { toast(errMsg(err), true); }
  };
  const gen = async () => { if (confirm("This invalidates your existing API tokens (e.g. in phone apps). Continue?")) setTok(await api<string>("/api/profile/generate_auth_token/", { method: "POST" })); };
  return (
    <>
      <h1>Settings</h1>
      <form onSubmit={save} class="narrow">
        <label>First name<input value={p.first_name} onInput={(e) => setP({ ...p, first_name: (e.target as HTMLInputElement).value })} /></label>
        <label>Last name<input value={p.last_name} onInput={(e) => setP({ ...p, last_name: (e.target as HTMLInputElement).value })} /></label>
        <label>Email<input type="email" value={p.email} onInput={(e) => setP({ ...p, email: (e.target as HTMLInputElement).value })} /></label>
        <label>New password<input type="password" autocomplete="new-password" value={pw} onInput={(e) => setPw((e.target as HTMLInputElement).value)} /></label>
        <button class="primary">Save</button>
      </form>
      <h2>API token</h2>
      <p class="muted">Use this token in mobile apps and scripts (<code>Authorization: Token …</code>).</p>
      <button onClick={gen}>Generate new token</button>
      {tok && <p><input readOnly value={tok} aria-label="API token" onFocus={(e) => (e.target as HTMLInputElement).select()} /></p>}
    </>
  );
}
