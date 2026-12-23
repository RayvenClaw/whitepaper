import { describe, expect, it } from "vitest";
import { ink, tagColors } from "./colors";
import { formatDay, formatTime } from "./dates";

describe("dates", () => {
  const d = new Date(2026, 1, 3, 0, 5);
  it("are written as chosen", () => {
    expect(formatDay(d, "iso")).toBe("2026-02-03");
    expect(formatDay(d, "dots")).toBe("03.02.2026");
    expect(formatDay(d, "slashes")).toBe("03/02/2026");
    expect(formatDay(d, "us")).toBe("02/03/2026");
    expect(formatDay(d, "words")).toBe("3 Feb 2026");
  });
  it("noon and midnight are twelve", () => {
    expect(formatTime(d, "24")).toBe("00:05");
    expect(formatTime(d, "12")).toBe("12:05 am");
    expect(formatTime(new Date(2026, 1, 3, 12, 0), "12")).toBe("12:00 pm");
  });
});

describe("ink", () => {
  it("is what can be read", () => {
    expect(ink("#ffff99")).toBe("#000");
    expect(ink("#0b6e6a")).toBe("#fff");
    // white on this green has a contrast of 3.4 only
    expect(ink("#33a02c")).toBe("#000");
  });
  it("leaves colours it does not know to the server", () => {
    expect(tagColors({ color: "red", text_color: "#123456" } as never)).toEqual({
      background: "red",
      color: "#123456",
    });
    expect(tagColors(undefined)).toEqual({ background: undefined, color: undefined });
  });
});
