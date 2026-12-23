// What the pages of the settings are made of.
import type { ComponentChildren } from "preact";
import { useLayoutEffect, useRef, useState } from "preact/hooks";
import { Icon } from "../../icons";
import { type Prefs, setPrefs } from "../../prefs";
import { attempt } from "../../ui";

/** Every choice is kept as soon as it is made. */
export const set = (patch: Parameters<typeof setPrefs>[0]) => attempt(() => setPrefs(patch));

export function Card({
  title,
  hint,
  resets,
  children,
}: {
  title: ComponentChildren;
  hint?: ComponentChildren;
  /** The choices of this card, which can then be put back together; or what does it. */
  resets?: (keyof Prefs)[] | (() => void);
  children: ComponentChildren;
}) {
  return (
    <section class="card">
      <header>
        <h2>{title}</h2>
        {resets && (
          <button
            type="button"
            class="quiet"
            aria-label={`Put “${title}” back to how it was`}
            onClick={() =>
              typeof resets === "function" ? resets() : set(Object.fromEntries(resets.map((k) => [k, undefined])))
            }
          >
            Reset
          </button>
        )}
      </header>
      {hint && <p class="muted">{hint}</p>}
      {children}
    </section>
  );
}

const Text = ({ label, hint }: { label: ComponentChildren; hint?: ComponentChildren }) => (
  <span class="what">
    {label}
    {hint && <small>{hint}</small>}
  </span>
);

interface RowProps {
  label: ComponentChildren;
  hint?: ComponentChildren;
  children: ComponentChildren;
}
/** One control with its name. */
export const Row = (p: RowProps) => (
  <label class="setting">
    <Text {...p} />
    <span class="control">{p.children}</span>
  </label>
);
/** Several controls (or buttons), which bring their own names. */
export const Rows = (p: RowProps) => (
  <div class="setting">
    <Text {...p} />
    <span class="control">{p.children}</span>
  </div>
);

export const Switch = ({
  label,
  hint,
  on,
  disabled,
  onChange,
}: {
  label: ComponentChildren;
  hint?: ComponentChildren;
  on: boolean;
  disabled?: boolean;
  onChange: (on: boolean) => void;
}) => (
  <label class="setting switch">
    <Text label={label} hint={hint} />
    <input
      type="checkbox"
      role="switch"
      aria-checked={on}
      checked={on}
      disabled={disabled}
      onChange={(e) => onChange(e.currentTarget.checked)}
    />
  </label>
);

export function Pick<K extends string | number>({
  label,
  hint,
  value,
  options,
  onChange,
}: {
  label: ComponentChildren;
  hint?: ComponentChildren;
  value: K;
  options: (readonly [K, string])[];
  onChange: (v: K) => void;
}) {
  return (
    <Row label={label} hint={hint}>
      <select value={value} onChange={(e) => onChange(options.find(([k]) => String(k) === e.currentTarget.value)![0])}>
        {options.map(([k, l]) => (
          <option key={k} value={k}>
            {l}
          </option>
        ))}
      </select>
    </Row>
  );
}

/** A text that is kept when the field is left. What is typed stays, whatever is drawn anew meanwhile. */
export function Entry({
  value,
  rows,
  number,
  onSave,
  ...rest
}: {
  value: string;
  /** Several lines. */
  rows?: number;
  onSave: (text: string) => Promise<unknown>;
  /** Digits only. */
  number?: boolean;
  min?: number;
  max?: number;
  maxLength?: number;
  placeholder?: string;
}) {
  const [text, setText] = useState(value);
  // before anybody can type into what was drawn
  useLayoutEffect(() => setText(value), [value]);
  const kept = useRef(value);
  kept.current = value;
  const on = {
    value: text,
    onInput: (e: { currentTarget: { value: string } }) => setText(e.currentTarget.value),
    onChange: async () => {
      if (text.trim() !== value) await onSave(text.trim());
      // what is kept now: the old one if it was refused; a moment later, once that has been drawn
      setTimeout(() => setText(kept.current));
    },
  };
  if (rows) return <textarea rows={rows} {...on} />;
  return number ? <input type="number" {...rest} {...on} /> : <input type="text" {...rest} {...on} />;
}

/** A list to put in order and to switch off parts of. */
export function Arrange<K extends string | number>({
  items,
  hidden,
  label,
  onChange,
}: {
  /** In their present order; `fixed`: cannot be switched off. */
  items: { key: K; label: string; fixed?: boolean }[];
  hidden: K[];
  label: string;
  onChange: (order: K[], hidden: K[]) => void;
}) {
  const keys = items.map((i) => i.key);
  const list = useRef<HTMLUListElement>(null);
  // an entry that is moved with the keyboard takes the focus along, so that it can be moved on
  const moved = useRef<{ key: K; by: number } | null>(null);
  useLayoutEffect(() => {
    if (!moved.current) return;
    const { key, by } = moved.current;
    moved.current = null;
    const [up, down] = list.current?.children[keys.indexOf(key)]?.querySelectorAll("button") ?? [];
    const [wanted, other] = by < 0 ? [up, down] : [down, up];
    (wanted?.disabled ? other : wanted)?.focus();
  });
  const move = (at: number, by: number) => {
    moved.current = { key: keys[at], by };
    const next = [...keys];
    next.splice(at + by, 0, ...next.splice(at, 1));
    onChange(next, hidden);
  };
  return (
    <ul class="arrange" aria-label={label} ref={list}>
      {items.map(({ key, label: name, fixed }, i) => (
        <li key={key}>
          <label class="inline">
            <input
              type="checkbox"
              checked={!hidden.includes(key)}
              disabled={fixed}
              onChange={(e) =>
                onChange(keys, e.currentTarget.checked ? hidden.filter((x) => x !== key) : [...hidden, key])
              }
            />
            {name}
          </label>
          <button
            type="button"
            class="quiet"
            disabled={i === 0}
            aria-label={`Move ${name} up`}
            onClick={() => move(i, -1)}
          >
            <Icon name="up" />
          </button>
          <button
            type="button"
            class="quiet"
            disabled={i === items.length - 1}
            aria-label={`Move ${name} down`}
            onClick={() => move(i, 1)}
          >
            <Icon name="down" />
          </button>
        </li>
      ))}
    </ul>
  );
}
