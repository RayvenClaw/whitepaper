import { useRef, useState } from "preact/hooks";
import { AboutFields } from "../about";
import { fileChanged } from "../api";
import { CropProposals } from "../crops";
import { type About, prefs } from "../prefs";
import { me } from "../session";
import { Link } from "../ui";
import { upload, uploads } from "../uploads";

/** So that nobody has to open it to see that something is set. */
const summary = (a: About) => {
  const n = a.tags.length + (a.correspondent ? 1 : 0) + (a.document_type ? 1 : 0) + (a.created ? 1 : 0);
  return n ? ` (${n} set)` : "";
};

export default function Upload() {
  const [over, setOver] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const [about, setAbout] = useState(prefs().upload);
  const [title, setTitle] = useState("");
  const pick = (list: FileList | null) => {
    if (!list?.length) return;
    void upload([...list], about, title.trim());
    setTitle("");
  };
  return (
    <>
      <h1>Upload</h1>
      <details class="details">
        <summary>Labels for these files{summary(about)}</summary>
        <label>
          Title
          <input
            value={title}
            maxLength={128}
            placeholder="For a single file; otherwise the file's name"
            onInput={(e) => setTitle(e.currentTarget.value)}
          />
        </label>
        <AboutFields about={about} onChange={setAbout} />
        <p class="muted">
          Choose them before the files. What every document gets is set under <Link href="/settings">Settings</Link>.
        </p>
      </details>
      <div
        class={`drop${over ? " over" : ""}`}
        onDragOver={(e) => {
          e.preventDefault();
          setOver(true);
        }}
        onDragLeave={() => setOver(false)}
        onDrop={(e) => {
          e.preventDefault();
          setOver(false);
          pick(e.dataTransfer?.files ?? null);
        }}
      >
        <p>Drop files here (or on any other page), or</p>
        <button class="primary" onClick={() => input.current?.click()}>
          Choose files
        </button>
        <input
          ref={input}
          type="file"
          multiple
          hidden
          onChange={(e) => {
            const el = e.target as HTMLInputElement;
            pick(el.files);
            // so that choosing the same file again is a change
            el.value = "";
          }}
        />
      </div>
      <p>
        Paper in front of you? <Link href="/upload/scan">Photograph its pages</Link> and save them as one PDF. Or{" "}
        <Link href="/write">write a memo or a letter</Link>.
      </p>
      {me.value?.user.is_superuser && (
        <p>
          Coming from paperless-ngx? <Link href="/upload/import">Import everything at once</Link>.
        </p>
      )}
      <ul class="uploads">
        {uploads.value.map((it) => (
          <li key={it.id}>
            <span class={`st ${it.status}`}>{it.status}</span> <b>{it.name}</b>
            {it.status === "success" && it.docId && (
              <>
                {" "}
                — <Link href={`/documents/${it.docId}`}>open document</Link>
                <CropProposals id={it.docId} onChanged={() => fileChanged(it.docId as number)} />
              </>
            )}
            {it.status === "failure" && <div class="err">{it.msg}</div>}
            {it.status === "revoked" && it.msg && <div class="muted">{it.msg}</div>}
          </li>
        ))}
      </ul>
    </>
  );
}
