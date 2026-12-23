// How days and times are written, as chosen in the settings.
export type DateFormat = "auto" | "iso" | "dots" | "slashes" | "us" | "words";
export type TimeFormat = "auto" | "24" | "12";

const two = (n: number) => String(n).padStart(2, "0");
export const isoDay = (d = new Date()) => `${d.getFullYear()}-${two(d.getMonth() + 1)}-${two(d.getDate())}`;

export function formatDay(d: Date, how: DateFormat): string {
  const [y, m, day] = [d.getFullYear(), two(d.getMonth() + 1), two(d.getDate())];
  switch (how) {
    case "iso":
      return isoDay(d);
    case "dots":
      return `${day}.${m}.${y}`;
    case "slashes":
      return `${day}/${m}/${y}`;
    case "us":
      return `${m}/${day}/${y}`;
    case "words":
      return d.toLocaleDateString("en-GB", { day: "numeric", month: "short", year: "numeric" });
    default:
      return d.toLocaleDateString();
  }
}

export const formatTime = (d: Date, how: TimeFormat): string =>
  how === "24"
    ? `${two(d.getHours())}:${two(d.getMinutes())}`
    : how === "12"
      ? `${d.getHours() % 12 || 12}:${two(d.getMinutes())} ${d.getHours() < 12 ? "am" : "pm"}`
      : d.toLocaleTimeString([], { timeStyle: "short" });
