// The site's Worker (site/worker.mjs) serving the demo's media from R2:
// the sized copies the media script makes, and the whole picture when a
// copy isn't uploaded.
import { expect, spyOn, test } from "bun:test";
// @ts-expect-error The Worker is plain JavaScript, without types.
import worker from "../site/worker.mjs";
import { pictureWidths, sizedFile } from "./media-format";

type Stored = { bytes: Uint8Array; type: string; etag: string };

/** An R2 bucket holding `objects`, as the Worker uses one. */
function bucket(objects: Record<string, Stored>) {
  const uploaded = new Date(Date.UTC(2026, 11, 1));
  const object = (stored: Stored, range?: { offset: number; length: number }) => ({
    size: stored.bytes.length,
    httpEtag: `"${stored.etag}"`,
    uploaded,
    range,
    writeHttpMetadata: (headers: Headers) => headers.set("Content-Type", stored.type),
  });
  return {
    async head(key: string) {
      const stored = objects[key];
      return stored ? object(stored) : null;
    },
    async get(key: string, { range }: { range?: Headers } = {}) {
      const stored = objects[key];
      if (!stored) return null;
      const size = stored.bytes.length;
      const asked = range?.get("Range")?.match(/^bytes=(\d*)-(\d*)$/);
      if (!asked) return { ...object(stored), body: new Blob([stored.bytes]).stream() };
      const [from, to] = [asked[1], asked[2]];
      const offset = from ? Number(from) : size - Number(to);
      if (offset >= size) throw new Error("get: The requested range is not satisfiable (10039)");
      const end = from && to ? Math.min(Number(to), size - 1) : size - 1;
      const length = end - offset + 1;
      return {
        ...object(stored, { offset, length }),
        body: new Blob([stored.bytes.slice(offset, end + 1)]).stream(),
      };
    },
  };
}

const bytes = (length: number) => new Uint8Array(length).map((_, i) => i % 251);
const poster = { bytes: bytes(6000), type: "image/jpeg", etag: "poster" };
const small = { bytes: bytes(600), type: "image/webp", etag: "small" };
const env = {
  DEMO_MEDIA: bucket({
    "sintel-poster.jpg": poster,
    "sintel-poster.w240.webp": small,
    "spring-poster.jpg": poster,
    "sintel-720p.mp4": { bytes: bytes(9000), type: "video/mp4", etag: "video" },
  }),
};

function get(path: string, headers: Record<string, string> = {}, method = "GET"): Promise<Response> {
  return worker.fetch(new Request(`https://bosh.media/demo/media/${path}`, { method, headers }), env);
}

test("each width made is served for the client's ask", async () => {
  const copies = Object.fromEntries(
    pictureWidths.map((width, i) => [sizedFile("hero-poster.jpg", width), { ...small, etag: `copy-${i}` }]),
  );
  const media = { DEMO_MEDIA: bucket({ "hero-poster.jpg": poster, ...copies }) };
  for (const [i, width] of pictureWidths.entries()) {
    const request = new Request(`https://bosh.media/demo/media/hero-poster.jpg?width=${width}`);
    const response: Response = await worker.fetch(request, media);
    expect(response.headers.get("ETag")).toBe(`"copy-${i}"`);
  }
});

test("a width gets its sized copy, with the copy's own type and ETag", async () => {
  const response = await get("sintel-poster.jpg?width=240");
  expect(response.status).toBe(200);
  expect(response.headers.get("Content-Type")).toBe("image/webp");
  expect(response.headers.get("ETag")).toBe('"small"');
  expect(response.headers.get("Content-Length")).toBe("600");
  expect(response.headers.get("Cache-Control")).toBe("public, max-age=86400");
  expect((await response.arrayBuffer()).byteLength).toBe(600);
});

test("a width the client doesn't ask for isn't looked up", async () => {
  const media = { DEMO_MEDIA: bucket({ "hero-poster.jpg": poster, "hero-poster.w300.webp": small }) };
  const request = new Request("https://bosh.media/demo/media/hero-poster.jpg?width=300");
  const response: Response = await worker.fetch(request, media);
  expect(response.headers.get("ETag")).toBe('"poster"');
});

test("a copy not uploaded falls back to the whole picture", async () => {
  for (const path of ["spring-poster.jpg?width=240", "sintel-poster.jpg?width=720", "sintel-poster.jpg"]) {
    const response = await get(path);
    expect(response.status).toBe(200);
    expect(response.headers.get("Content-Type")).toBe("image/jpeg");
    expect(response.headers.get("ETag")).toBe('"poster"');
    expect(response.headers.get("Content-Length")).toBe("6000");
  }
});

test("a malformed width, or one the client doesn't ask for, gets the whole picture", async () => {
  for (const width of ["", "abc", "0", "-240", "240.5", "1e3", "0240", "2000", "99999999999999999999", "%F0%9F"]) {
    const response = await get(`sintel-poster.jpg?width=${width}`);
    expect(response.status).toBe(200);
    expect(response.headers.get("ETag")).toBe('"poster"');
  }
});

test("a width is ignored for media other than pictures", async () => {
  const response = await get("sintel-720p.mp4?width=240");
  expect(response.headers.get("ETag")).toBe('"video"');
});

test("a copy that can't be read is a plain 502 with the site's headers, not the whole picture", async () => {
  const stored = bucket({ "hero-poster.jpg": poster });
  const failing = {
    head: stored.head,
    get: (key: string, options?: { range?: Headers }) =>
      key.endsWith(".w240.webp") ? Promise.reject(new Error("get: internal error (10001)")) : stored.get(key, options),
  };
  const logged = spyOn(console, "error").mockImplementation(() => {});
  try {
    const request = new Request("https://bosh.media/demo/media/hero-poster.jpg?width=240");
    const response: Response = await worker.fetch(request, { DEMO_MEDIA: failing });
    expect(response.status).toBe(502);
    expect(await response.text()).toBe("");
    expect(Object.fromEntries(response.headers)).toEqual({
      "strict-transport-security": "max-age=31536000",
      "x-content-type-options": "nosniff",
      "referrer-policy": "strict-origin-when-cross-origin",
    });
    expect(logged).toHaveBeenCalledTimes(1);
  } finally {
    logged.mockRestore();
  }
});

test("a range of a sized copy is a range of the copy", async () => {
  const response = await get("sintel-poster.jpg?width=240", { Range: "bytes=100-199" });
  expect(response.status).toBe(206);
  expect(response.headers.get("Content-Range")).toBe("bytes 100-199/600");
  expect(response.headers.get("Content-Length")).toBe("100");
  expect((await response.arrayBuffer()).byteLength).toBe(100);
});

test("a range past a sized copy's end is refused with its size", async () => {
  const response = await get("sintel-poster.jpg?width=240", { Range: "bytes=700-" });
  expect(response.status).toBe(416);
  expect(response.headers.get("Content-Range")).toBe("bytes */600");
});

test("a range of a missing copy is a range of the whole picture", async () => {
  const response = await get("spring-poster.jpg?width=240", { Range: "bytes=100-199" });
  expect(response.status).toBe(206);
  expect(response.headers.get("Content-Range")).toBe("bytes 100-199/6000");
});

test("an unchanged sized copy is a 304, and a changed one is sent", async () => {
  const same = await get("sintel-poster.jpg?width=240", { "If-None-Match": '"small"' });
  expect(same.status).toBe(304);
  expect(same.headers.get("ETag")).toBe('"small"');
  // A browser holding the whole picture from before the copies were uploaded.
  const before = await get("sintel-poster.jpg?width=240", { "If-None-Match": '"poster"' });
  expect(before.status).toBe(200);
  expect(before.headers.get("ETag")).toBe('"small"');
});

test("HEAD describes the sized copy without a body", async () => {
  const response = await get("sintel-poster.jpg?width=240", {}, "HEAD");
  expect(response.status).toBe(200);
  expect(response.headers.get("Content-Length")).toBe("600");
  expect(response.headers.get("Content-Type")).toBe("image/webp");
  expect(await response.text()).toBe("");
});
