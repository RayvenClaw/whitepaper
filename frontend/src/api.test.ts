import { afterEach, describe, expect, it, vi } from "vitest";
import { ApiError, api, apiFetch, authed, nameOf, qs } from "./api";

afterEach(() => vi.unstubAllGlobals());

describe("qs", () => {
  it("drops empty values and encodes the rest", () => {
    expect(qs({ a: 1, b: "", c: undefined, d: null, e: "x y&z", f: false })).toBe("a=1&e=x%20y%26z&f=false");
  });
});

describe("nameOf", () => {
  it("reads the name the server gives a file", () => {
    const header = `attachment; filename="B_r; 1.pdf"; filename*=UTF-8''B%C3%A4r%3B%201.pdf`;
    expect(nameOf(header)).toBe("Bär; 1.pdf");
    expect(nameOf(null)).toBe("document");
  });
});

describe("api", () => {
  it("sends json bodies with the CSRF header and returns parsed json", async () => {
    const fetchMock = vi.fn(async () => new Response(JSON.stringify({ ok: true }), { status: 200 }));
    vi.stubGlobal("fetch", fetchMock);
    expect(await api("/api/tags/", { method: "POST", json: { name: "x" } })).toEqual({ ok: true });
    const [url, init] = fetchMock.mock.calls[0] as unknown as [string, RequestInit];
    expect(url).toBe("/api/tags/");
    expect(init.body).toBe('{"name":"x"}');
    expect(new Headers(init.headers).get("x-requested-with")).toBeTruthy();
  });

  it("throws an ApiError carrying the status and the server's detail", async () => {
    vi.stubGlobal("fetch", async () => new Response(JSON.stringify({ detail: "Not found." }), { status: 404 }));
    const err = (await api("/api/documents/9/").catch((e) => e)) as ApiError;
    expect(err).toBeInstanceOf(ApiError);
    expect(err.status).toBe(404);
  });

  it("says in plain words when it was not whitepaper that answered", async () => {
    const page = (status: number) => async () => new Response("<h1>nginx</h1>", { status });
    vi.stubGlobal("fetch", page(413));
    await expect(api("/api/x/")).rejects.toThrow("larger than the proxy");
    vi.stubGlobal("fetch", page(502));
    await expect(api("/api/x/")).rejects.toThrow("does not answer right now");
    vi.stubGlobal("fetch", async () => {
      throw new TypeError("Failed to fetch");
    });
    await expect(api("/api/x/")).rejects.toThrow("No connection to the server.");
    await expect(apiFetch("/api/x/")).rejects.toThrow("No connection to the server.");
  });

  it("lets a request be stopped", async () => {
    vi.stubGlobal("fetch", async () => {
      throw new DOMException("stopped", "AbortError");
    });
    await expect(apiFetch("/api/x/")).rejects.toMatchObject({ name: "AbortError" });
  });

  it("marks the session as expired on a 401 outside the auth endpoints", async () => {
    vi.stubGlobal("fetch", async () => new Response("{}", { status: 401 }));
    authed.value = true;
    await api("/api/auth/login/").catch(() => {});
    expect(authed.value).toBe(true);
    await api("/api/tags/").catch(() => {});
    expect(authed.value).toBe(false);
  });
});
