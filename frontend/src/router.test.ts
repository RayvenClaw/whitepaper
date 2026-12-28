import { beforeAll, describe, expect, it, vi } from "vitest";
import { match, navigate, params, path, setGuard } from "./router";

describe("router", () => {
  beforeAll(() => {
    vi.stubGlobal("scrollTo", () => {}); // jsdom does not implement it
  });

  it("matches patterns and decodes parameters", () => {
    expect(match("/documents/:id", "/documents/42")).toEqual({ id: "42" });
    expect(match("/tags/:name/edit", "/tags/a%20b/edit?x=1")).toEqual({ name: "a b" });
    expect(match("/documents/:id", "/documents")).toBeNull();
    expect(match("/documents/:id", "/tags/42")).toBeNull();
    expect(match("/", "/")).toEqual({});
    expect(match("/settings/:part", "/settings/%")).toBeNull();
  });

  it("navigates, updating the signal and the address bar", () => {
    navigate("/documents?query=a&page=2");
    expect(path.value).toBe("/documents?query=a&page=2");
    expect(location.pathname + location.search).toBe("/documents?query=a&page=2");
    expect(params().get("page")).toBe("2");
    navigate("/tags", true);
    expect(location.pathname).toBe("/tags");
    expect(params().get("page")).toBeNull();
  });
});

describe("leaving a page with unsaved input", () => {
  beforeAll(() => {
    vi.stubGlobal("scrollTo", () => {});
  });

  it("stays while the guard says no", () => {
    navigate("/documents/1");
    setGuard(() => false);
    expect(navigate("/tasks")).toBe(false);
    expect(path.value).toBe("/documents/1");
    // the Back button has already changed the address
    history.replaceState(null, "", "/tasks");
    dispatchEvent(new PopStateEvent("popstate"));
    expect([path.value, location.pathname]).toEqual(["/documents/1", "/documents/1"]);
    setGuard(null);
    expect(navigate("/tasks")).toBe(true);
  });
});
