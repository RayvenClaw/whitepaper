import { signal } from "@preact/signals";
import type { ComponentChildren, JSX } from "preact";
import { useEffect, useLayoutEffect, useRef, useState } from "preact/hooks";
import { fileUrl } from "./api";
import { formatDay, formatTime } from "./dates";
import { Icon } from "./icons";
import { prefs } from "./prefs";
import { navigate } from "./router";
import { appName } from "./session";

interface Toast {
  id: number;
  msg: string;
  error?: boolean;
  /** A word that does something about it, e.g. "Undo". */
  action?: [string, () => void];
}
export const toasts = signal<Toast[]>([]);
let tid = 0;
const drop = (id: number) => {
  toasts.value = toasts.value.filter((t) => t.id !== id);
};
export function toast(msg: string, error = false, action?: Toast["action"]) {
  const id = ++tid;
  toasts.value = [...toasts.value, { id, msg, error, action }];
  setTimeout(drop, action ? 10_000 : error ? 6000 : 3000, id);
}
export const errMsg = (e: unknown) => {
  if (e && typeof e === "object" && "body" in e) {
    const b = (e as { body: unknown }).body;
    if (b && typeof b === "object")
      return (
        Object.entries(b as Record<string, unknown>)
          // these two are about the request as a whole, the others name a field
          .map(([k, v]) => (/^(detail|non_field_errors)$/.test(k) ? "" : `${k}: `) + [v].flat().join(" "))
          .join("; ")
      );
  }
  return e instanceof Error ? e.message : String(e);
};

/** Run an action; a failure becomes a message instead of an unhandled rejection. */
export async function attempt(action: () => Promise<unknown>) {
  try {
    await action();
  } catch (e) {
    toast(errMsg(e), true);
  }
}

/** Copy text. Browsers offer navigator.clipboard on HTTPS and localhost only, so plain HTTP takes the old way. */
export async function copyText(text: string) {
  try {
    if (navigator.clipboard) await navigator.clipboard.writeText(text);
    else {
      const t = document.createElement("textarea");
      t.value = text;
      t.style.cssText = "position:fixed;opacity:0";
      document.body.append(t);
      t.select();
      const ok = document.execCommand("copy");
      t.remove();
      if (!ok) throw new Error();
    }
    toast("Copied");
  } catch {
    toast("Could not copy. Select the text and copy it yourself.", true);
  }
}

/** The mark (a page on the brand tile) with the name beside it. */
export function Logo() {
  return (
    <span class="logo">
      <svg viewBox="0 0 32 32" aria-hidden="true">
        <rect width="32" height="32" rx="9" />
        <path
          d="M10 7.5h8l4.5 4.5v12.5H10zM18 7.5V12h4.5M13.5 16.5H19M13.5 20.5H19"
          fill="none"
          stroke="currentColor"
          stroke-width="2"
          stroke-linecap="round"
          stroke-linejoin="round"
        />
      </svg>
      <span>{appName()}</span>
    </span>
  );
}

/** The top of a page: its name, and at the other end what can be done with all of it. */
export const Head = ({ title, children }: { title: ComponentChildren; children?: ComponentChildren }) => (
  <header class="head">
    <h1>{title}</h1>
    {children && <div class="actions">{children}</div>}
  </header>
);

export function Tabs<K extends string>({
  tabs,
  value,
  label,
  onChange,
}: {
  tabs: readonly (readonly [K, string])[];
  value: K;
  label: string;
  onChange: (k: K) => void;
}) {
  const list = useRef<HTMLDivElement>(null);
  // on a phone the list scrolls sideways: the chosen one must not be out of sight
  useEffect(() => {
    const on = list.current?.querySelector<HTMLElement>("[aria-selected=true]");
    if (on && list.current) list.current.scrollLeft = on.offsetLeft - list.current.offsetLeft - 24;
  }, [value]);
  return (
    <div
      class="tabs"
      role="tablist"
      aria-label={label}
      ref={list}
      onKeyDown={(e) => {
        const by = { ArrowRight: 1, ArrowLeft: -1 }[e.key];
        if (!by) return;
        const at = tabs.findIndex(([k]) => k === value);
        const next = (at + by + tabs.length) % tabs.length;
        onChange(tabs[next][0]);
        (list.current?.children[next] as HTMLElement | undefined)?.focus();
      }}
    >
      {tabs.map(([k, l]) => (
        <button
          key={k}
          type="button"
          role="tab"
          aria-selected={k === value}
          tabIndex={k === value ? 0 : -1}
          class={k === value ? "on" : ""}
          onClick={() => onChange(k)}
        >
          {l}
        </button>
      ))}
    </div>
  );
}

/** One of a few choices, side by side. */
export function Seg<K extends string | number>({
  options,
  value,
  label,
  onChange,
}: {
  options: readonly (readonly [K, ComponentChildren, string?])[];
  value: K;
  label: string;
  onChange: (k: K) => void;
}) {
  return (
    <div class="seg" role="group" aria-label={label}>
      {options.map(([k, l, title]) => (
        <button
          key={k}
          type="button"
          aria-pressed={k === value}
          aria-label={title}
          title={title}
          onClick={() => onChange(k)}
        >
          {l}
        </button>
      ))}
    </div>
  );
}

export function Toasts() {
  return (
    <div class="toasts" role="status" aria-live="polite">
      {toasts.value.map((t) => (
        <div key={t.id} class={`toast${t.error ? " err" : ""}`}>
          {t.msg}
          {t.action && (
            <button
              onClick={() => {
                drop(t.id);
                t.action?.[1]();
              }}
            >
              {t.action[0]}
            </button>
          )}
        </div>
      ))}
    </div>
  );
}

export function Link({
  href,
  children,
  class: c,
  title,
  current,
  tabIndex,
  onFollow,
}: {
  href: string;
  children: ComponentChildren;
  class?: string;
  title?: string;
  /** This link is the page being shown (navigation menus). */
  current?: boolean;
  tabIndex?: number;
  /** Runs just before the page changes. */
  onFollow?: () => void;
}) {
  return (
    <a
      href={href}
      title={title}
      class={current ? "active" : c}
      tabIndex={tabIndex}
      aria-current={current ? "page" : undefined}
      onClick={(e: MouseEvent) => {
        if (e.metaKey || e.ctrlKey || e.shiftKey || e.button) return;
        e.preventDefault();
        onFollow?.();
        navigate(href);
      }}
    >
      {children}
    </a>
  );
}

export function Thumb({ d, title = "" }: { d: { id: number; modified?: string }; title?: string }) {
  const src = fileUrl(d, "thumb");
  const [bad, setBad] = useState("");
  if (bad === src) return <div class="thumb ph" aria-hidden="true" />;
  return <img class="thumb" src={src} alt={title} loading="lazy" decoding="async" onError={() => setBad(src)} />;
}

export function Async<P extends object>({
  load,
  ...props
}: { load: () => Promise<{ default: (p: P) => JSX.Element }> } & P) {
  const [C, setC] = useState<((p: P) => JSX.Element) | null>(null);
  const [failed, setFailed] = useState(false);
  useEffect(() => {
    let on = true;
    load()
      .then((m) => on && setC(() => m.default))
      .catch(() => on && setFailed(true));
    return () => {
      on = false;
    };
  }, [load]);
  // typically the server was updated and the old page's files are gone
  if (failed)
    return (
      <p>
        This page could not be loaded. <button onClick={() => location.reload()}>Reload</button>
      </p>
    );
  return C ? <C {...(props as unknown as P)} /> : <p class="muted">Loading…</p>;
}

export function Modal({
  title,
  onClose,
  class: c = "",
  children,
}: {
  title: string;
  onClose: () => void;
  class?: string;
  children: ComponentChildren;
}) {
  const box = useRef<HTMLDivElement>(null);
  const close = useRef(onClose);
  close.current = onClose;
  // Focus moves into the dialog, stays there (Tab wraps around) and returns to where it was.
  // Before paint, so that a key pressed right after opening already lands inside.
  useLayoutEffect(() => {
    const before = document.activeElement as HTMLElement | null;
    const stops = () =>
      [...box.current!.querySelectorAll<HTMLElement>("a[href],button,input,select,textarea")].filter(
        (e) => !(e as HTMLButtonElement).disabled,
      );
    (stops()[0] ?? box.current!).focus();
    const k = (e: KeyboardEvent) => {
      if (e.key === "Escape") close.current();
      if (e.key !== "Tab") return;
      const all = stops();
      const at = document.activeElement as HTMLElement;
      const edge = e.shiftKey ? all[0] : all[all.length - 1];
      if (at === edge || !box.current!.contains(at)) {
        e.preventDefault();
        (e.shiftKey ? all[all.length - 1] : all[0])?.focus();
      }
    };
    addEventListener("keydown", k);
    return () => {
      removeEventListener("keydown", k);
      before?.focus();
    };
  }, []);
  // A click beside the dialog does not close it: it would throw away what was typed, or a key shown only once.
  return (
    <div class="modal-bg">
      <div class={`modal ${c}`} role="dialog" aria-modal="true" aria-label={title} tabIndex={-1} ref={box}>
        <h2>{title}</h2>
        {children}
      </div>
    </div>
  );
}

/** Text as it is, which may be longer or wider than its box. */
export const Verbatim = ({ label, children }: { label: string; children: ComponentChildren }) => (
  // biome-ignore lint/a11y/noNoninteractiveTabindex: what scrolls has to be reachable with the keyboard
  <pre class="content" role="region" aria-label={label} tabIndex={0}>
    {children}
  </pre>
);

/**
 * Rows ticked in a list. With Shift, all from the one ticked before to this one follow it, as in other programs.
 */
export function useTicked(ids: number[]) {
  const [ticked, setTicked] = useState<Set<number>>(new Set());
  const before = useRef<number | null>(null);
  const toggle = (id: number, range = false) => {
    const next = new Set(ticked);
    const on = !next.has(id);
    const [a, b] = [ids.indexOf(before.current ?? -1), ids.indexOf(id)];
    const all = range && a >= 0 && b >= 0 ? ids.slice(Math.min(a, b), Math.max(a, b) + 1) : [id];
    for (const x of all) on ? next.add(x) : next.delete(x);
    before.current = id;
    setTicked(next);
  };
  return [ticked, setTicked, toggle] as const;
}

/** The box before a row, see `useTicked`. */
export const Tick = ({
  id,
  name,
  on,
  onToggle,
}: {
  id: number;
  name: string;
  on: boolean;
  onToggle: ReturnType<typeof useTicked>[2];
}) => (
  <input
    type="checkbox"
    aria-label={`Select ${name}`}
    checked={on}
    // Shift would select the text in between
    onMouseDown={(e) => e.shiftKey && e.preventDefault()}
    onClick={(e) => onToggle(id, e.shiftKey)}
  />
);

/**
 * A heading that sorts by its column; a second click turns the order round. A `-` before an order is the same
 * from the other end, and `first` the one a click starts with.
 */
export function SortHead({
  by,
  first = by,
  order,
  onOrder,
  class: cls,
  children,
}: {
  by: string;
  first?: string;
  order: string;
  onOrder: (o: string) => void;
  class?: string;
  children: ComponentChildren;
}) {
  const down = order === `-${by}`;
  const on = down || order === by;
  return (
    <th class={cls} aria-sort={on ? (down ? "descending" : "ascending") : undefined}>
      <button type="button" class="sorter" onClick={() => onOrder(on ? (down ? by : `-${by}`) : first)}>
        {children}
        {on && <Icon name={down ? "down" : "up"} />}
      </button>
    </th>
  );
}

export const PAGE_SIZES = [10, 25, 50, 100, 200];

export function Pager({
  page,
  count,
  size,
  onPage,
  onSize,
}: {
  page: number;
  count: number;
  size: number;
  onPage: (p: number) => void;
  onSize?: (n: number) => void;
}) {
  const pages = Math.max(1, Math.ceil(count / size));
  return (
    <nav class="pager" aria-label="Pagination">
      <button disabled={page <= 1} onClick={() => onPage(page - 1)}>
        ‹ Prev
      </button>
      <span>
        Page {page} / {pages} · {count} {count === 1 ? "item" : "items"}
      </span>
      <button disabled={page >= pages} onClick={() => onPage(page + 1)}>
        Next ›
      </button>
      {onSize && (
        <select aria-label="Documents on a page" value={size} onChange={(e) => onSize(Number(e.currentTarget.value))}>
          {PAGE_SIZES.map((n) => (
            <option key={n} value={n}>
              {n} per page
            </option>
          ))}
        </select>
      )}
    </nav>
  );
}

export const fmtBytes = (n: number) => {
  const units = ["B", "KB", "MB", "GB", "TB"];
  let i = 0;
  for (; n >= 1024 && i < units.length - 1; i++) n /= 1024;
  return `${n.toLocaleString([], { maximumFractionDigits: n < 10 && i ? 1 : 0 })} ${units[i]}`;
};

/** A bare date ("2025-01-15") is that day everywhere; `new Date` would read it as UTC and show the day before in America. */
export const fmtDate = (s: string | null | undefined) =>
  s ? formatDay(new Date(/^\d{4}-\d{2}-\d{2}$/.test(s) ? `${s}T00:00` : s), prefs().dateFormat) : "";
export const fmtDateTime = (s: string | null | undefined) =>
  s ? `${fmtDate(s)}, ${formatTime(new Date(s), prefs().timeFormat)}` : "";
