import { signal } from "@preact/signals";
import type { ComponentChildren, JSX } from "preact";
import { useEffect, useState } from "preact/hooks";
import { blobUrl } from "./api";
import { navigate } from "./router";

export const toasts = signal<{ id: number; msg: string; error?: boolean }[]>([]);
let tid = 0;
export function toast(msg: string, error = false) {
  const id = ++tid;
  toasts.value = [...toasts.value, { id, msg, error }];
  setTimeout(() => (toasts.value = toasts.value.filter((t) => t.id !== id)), error ? 6000 : 3000);
}
export const errMsg = (e: unknown) => {
  if (e && typeof e === "object" && "body" in e) {
    const b = (e as { body: unknown }).body;
    if (b && typeof b === "object")
      return Object.entries(b as Record<string, unknown>)
        .map(([k, v]) => (k === "detail" ? String(v) : `${k}: ${[v].flat().join(" ")}`))
        .join("; ");
  }
  return e instanceof Error ? e.message : String(e);
};

export function Toasts() {
  return (
    <div class="toasts" role="status" aria-live="polite">
      {toasts.value.map((t) => (
        <div key={t.id} class={`toast${t.error ? " err" : ""}`}>
          {t.msg}
        </div>
      ))}
    </div>
  );
}

export function Link({ href, children, class: c }: { href: string; children: ComponentChildren; class?: string }) {
  return (
    <a
      href={href}
      class={c}
      onClick={(e: MouseEvent) => {
        if (e.metaKey || e.ctrlKey || e.shiftKey || e.button) return;
        e.preventDefault();
        navigate(href);
      }}
    >
      {children}
    </a>
  );
}

export function Thumb({ id, title }: { id: number; title: string }) {
  const [src, setSrc] = useState<string>();
  useEffect(() => {
    let on = true;
    blobUrl(`/api/documents/${id}/thumb/`)
      .then((u) => on && setSrc(u))
      .catch(() => {});
    return () => {
      on = false;
    };
  }, [id]);
  return src ? <img class="thumb" src={src} alt={title} loading="lazy" /> : <div class="thumb ph" aria-hidden="true" />;
}

export function Async<P extends object>({
  load,
  ...props
}: { load: () => Promise<{ default: (p: P) => JSX.Element }> } & P) {
  const [C, setC] = useState<((p: P) => JSX.Element) | null>(null);
  useEffect(() => {
    let on = true;
    load().then((m) => on && setC(() => m.default));
    return () => {
      on = false;
    };
  }, [load]);
  return C ? <C {...(props as unknown as P)} /> : <p class="muted">Loading…</p>;
}

export function Modal({
  title,
  onClose,
  children,
}: {
  title: string;
  onClose: () => void;
  children: ComponentChildren;
}) {
  useEffect(() => {
    const k = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    addEventListener("keydown", k);
    return () => removeEventListener("keydown", k);
  }, [onClose]);
  return (
    <div class="modal-bg" onClick={onClose}>
      <div class="modal" role="dialog" aria-modal="true" aria-label={title} onClick={(e) => e.stopPropagation()}>
        <h2>{title}</h2>
        {children}
      </div>
    </div>
  );
}

export function Pager({
  page,
  count,
  size,
  onPage,
}: {
  page: number;
  count: number;
  size: number;
  onPage: (p: number) => void;
}) {
  const pages = Math.max(1, Math.ceil(count / size));
  return (
    <nav class="pager" aria-label="Pagination">
      <button disabled={page <= 1} onClick={() => onPage(page - 1)}>
        ‹ Prev
      </button>
      <span>
        Page {page} / {pages} · {count} items
      </span>
      <button disabled={page >= pages} onClick={() => onPage(page + 1)}>
        Next ›
      </button>
    </nav>
  );
}

export const fmtDate = (s: string | null | undefined) => (s ? new Date(s).toLocaleDateString() : "");
