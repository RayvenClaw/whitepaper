import { useCallback, useRef } from "preact/hooks";

/** Run something every `ms` while the page is seen, and at once when it is seen again. Returns how to stop it. */
export function whileSeen(ms: number, run: () => unknown) {
  const t = setInterval(() => document.hidden || run(), ms);
  const back = () => document.hidden || run();
  document.addEventListener("visibilitychange", back);
  return () => {
    clearInterval(t);
    document.removeEventListener("visibilitychange", back);
  };
}

/** The same action, but it does not start again before it has ended: a double click sends a form once. */
export function useOnce(action: () => Promise<unknown>) {
  const latest = useRef(action);
  latest.current = action;
  const running = useRef(false);
  return useCallback(async () => {
    if (running.current) return;
    running.current = true;
    try {
      await latest.current();
    } finally {
      running.current = false;
    }
  }, []);
}
