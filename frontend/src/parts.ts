/** Files are sent in parts of this size: small enough for proxies that limit requests (Cloudflare: 100 MB). */
export const PART = 16 * 1024 * 1024;

/**
 * Where to go on sending `file`, or null if the server has all of it. An unfinished upload of the same file is
 * continued; with `fresh`, or if the server knows another file, it starts at the beginning.
 */
export function nextPart(
  job: { state: string; name: string; size: number; received: number } | null,
  file: { name: string; size: number },
  fresh: boolean,
): number | null {
  if (fresh || !job || job.name !== file.name || job.size !== file.size) return 0;
  if (job.state === "uploading") return job.received;
  return ["checking", "ready"].includes(job.state) ? null : 0;
}
