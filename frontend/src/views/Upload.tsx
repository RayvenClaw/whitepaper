import { useRef, useState } from "preact/hooks";
import { AboutFields } from "../about";
import { CropProposals } from "../crops";
import { type About, prefs } from "../prefs";
import { can, me } from "../session";
import { Head, Link } from "../ui";
import { progress, upload, uploads } from "../uploads";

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
  const p = progress();
  const pick = (list: FileList | null) => {
    if (!list?.length) return;
    void upload([...list], about, title.trim());
    setTitle("");
  };
  return (
    <>
      <Head title="Upload">
        <Link href="/upload/scan" class="button">
          Scan with the camera
        </Link>
        <Link href="/write" class="button">
          Write
        </Link>
        {me.value?.user.is_superuser && (
          <Link href="/upload/import" class="button">
            Import from paperless-ngx
          </Link>
        )}
      </Head>
      <details class="details card">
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
          Choose them before the files. What every document gets is set in the{" "}
          <Link href="/settings/new">settings</Link>.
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
      {p.all > 1 && (
        <p class="progress" role="status">
          {p.ended} of {p.all} done{p.sending && ". Keep this window open until all are sent."}
          <progress max={p.all} value={p.ended} aria-label="Files done" />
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
                {can("change_document") && <CropProposals id={it.docId} />}
              </>
            )}
            {it.notes?.map((n) => (
              <div key={n} class="muted">
                {n}
              </div>
            ))}
            {it.status === "failure" && <div class="err">{it.msg}</div>}
            {it.status === "revoked" && it.msg && <div class="muted">{it.msg}</div>}
          </li>
        ))}
      </ul>
    </>
  );
}
