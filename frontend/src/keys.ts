// Keys that do something wherever the page is. Single letters only count outside of fields, and not while a dialog is open.
import { useEffect, useRef } from "preact/hooks";
import { prefs } from "./prefs";

type Keys = Record<string, () => void>;
const layers: { current: Keys }[] = [];

const inField = (t: EventTarget | null) =>
  t instanceof HTMLElement &&
  (t.isContentEditable || (t.matches("input,select,textarea") && !t.matches("[type=checkbox]")));

/** How a key is written in the lists below: `k`, `?`, `mod+s` (Ctrl, or ⌘ on a Mac), and `g d` for one after the other. */
export function nameOfKey(e: Pick<KeyboardEvent, "key" | "ctrlKey" | "metaKey" | "altKey">): string {
  const key = e.key.length === 1 ? e.key.toLowerCase() : e.key;
  // AltGr writes characters on many keyboards and reports itself as Ctrl and Alt
  return (e.ctrlKey || e.metaKey) && !e.altKey ? `mod+${key}` : e.altKey && !e.ctrlKey ? `alt+${key}` : key;
}

let first = "";
let firstAt = 0;
function press(e: KeyboardEvent) {
  if (e.defaultPrevented || e.isComposing || e.repeat) return;
  const key = nameOfKey(e);
  const typing = inField(e.target);
  if (!key.startsWith("mod+") && (typing || !prefs().keys)) return;
  // a dialog has the page to itself
  if (document.querySelector(".modal")) return;
  const pair = first && Date.now() - firstAt < 1500 ? `${first} ${key}` : "";
  [first, firstAt] = ["", 0];
  // the page that was opened last goes first
  for (const wanted of pair ? [pair, key] : [key])
    for (const { current } of [...layers].reverse()) {
      const act = current[wanted];
      if (!act) continue;
      e.preventDefault();
      return act();
    }
  if (layers.some(({ current }) => Object.keys(current).some((k) => k.startsWith(`${key} `))))
    [first, firstAt] = [key, Date.now()];
}

/** These keys work while the component that calls this is shown. */
export function useKeys(keys: Keys) {
  const mine = useRef(keys);
  mine.current = keys;
  useEffect(() => {
    if (!layers.length) addEventListener("keydown", press);
    layers.push(mine);
    return () => {
      layers.splice(layers.indexOf(mine), 1);
      if (!layers.length) removeEventListener("keydown", press);
    };
  }, []);
}

/** Pages by the letter after `g`. */
export const GO: [string, string, string][] = [
  ["h", "/dashboard", "Dashboard"],
  ["d", "/documents", "Documents"],
  ["i", "/documents?inbox=true", "Inbox"],
  ["u", "/upload", "Upload"],
  ["m", "/manage", "Manage"],
  ["t", "/tasks", "Tasks"],
  ["s", "/settings", "Settings"],
];

const mac = () => /Mac|iP(hone|ad)/.test(navigator.platform);
/** `mod+k` as it stands on this keyboard. */
export const shown = (key: string) =>
  key
    .replace("mod+", mac() ? "⌘ " : "Ctrl ")
    .split(" ")
    .map((k) => (k.length === 1 ? k.toUpperCase() : k));

export const HELP: [string, [string, string][]][] = [
  [
    "Everywhere",
    [
      ["mod+k", "Find a document, label or page"],
      ["/", "Search"],
      ["?", "Show this list"],
      ...GO.map(([k, , label]): [string, string] => [`g ${k}`, `Go to: ${label}`]),
    ],
  ],
  [
    "On a document's page",
    [
      ["j", "Next document of the list"],
      ["k", "Previous document"],
      ["e", "Edit the title"],
      ["mod+s", "Save"],
    ],
  ],
  [
    "In the list of documents",
    [
      ["a", "Select all on this page, or none"],
      ["n", "Next page"],
      ["p", "Previous page"],
    ],
  ],
];
