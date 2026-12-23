import { useRef, useState } from "preact/hooks";
import { fileChanged } from "../api";
import { CropProposals } from "../crops";
import { me } from "../session";
import { Link } from "../ui";
import { upload, uploads } from "../uploads";

export default function Upload() {
  const [over, setOver] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const pick = (list: FileList | null) => {
    if (list?.length) void upload([...list]);
  };
  return (
    <>
      <h1>Upload</h1>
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
        Paper in front of you? <Link href="/upload/scan">Photograph its pages</Link> and save them as one PDF.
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
