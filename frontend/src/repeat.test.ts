import { h, render } from "preact";
import { afterEach, describe, expect, it, vi } from "vitest";
import { useOnce, whileSeen } from "./repeat";

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("whileSeen", () => {
  it("rests while the page is hidden and catches up when it is back", () => {
    vi.useFakeTimers();
    const hidden = vi.spyOn(document, "hidden", "get").mockReturnValue(false);
    const run = vi.fn();
    const stop = whileSeen(1000, run);
    vi.advanceTimersByTime(2000);
    expect(run).toHaveBeenCalledTimes(2);
    hidden.mockReturnValue(true);
    document.dispatchEvent(new Event("visibilitychange"));
    vi.advanceTimersByTime(60_000);
    expect(run).toHaveBeenCalledTimes(2);
    hidden.mockReturnValue(false);
    document.dispatchEvent(new Event("visibilitychange"));
    expect(run).toHaveBeenCalledTimes(3);
    stop();
    document.dispatchEvent(new Event("visibilitychange"));
    vi.advanceTimersByTime(5000);
    expect(run).toHaveBeenCalledTimes(3);
  });
});

describe("useOnce", () => {
  it("does not start again before it has ended", async () => {
    let end = () => {};
    const action = vi.fn(() => new Promise<void>((r) => (end = r)));
    let go = async () => {};
    const Form = () => {
      go = useOnce(action);
      return null;
    };
    render(h(Form, null), document.createElement("div"));
    const first = go();
    void go();
    expect(action).toHaveBeenCalledTimes(1);
    end();
    await first;
    void go();
    expect(action).toHaveBeenCalledTimes(2);
  });
});
