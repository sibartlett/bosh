const mediaPath = "/demo/media/";

export default {
  async fetch(request, env) {
    // public/_headers covers static assets only; responses made here need its headers too.
    const response = await route(request, env);
    const secured = new Response(response.body, response);
    secured.headers.set("Strict-Transport-Security", "max-age=31536000");
    secured.headers.set("X-Content-Type-Options", "nosniff");
    secured.headers.set("Referrer-Policy", "strict-origin-when-cross-origin");
    return secured;
  },
};

async function route(request, env) {
  const url = new URL(request.url);
  if (request.method !== "GET" && request.method !== "HEAD") {
    return new Response(null, { status: 405, headers: { Allow: "GET, HEAD" } });
  }
  if (url.pathname.startsWith(mediaPath)) {
    return serveMedia(request, env.DEMO_MEDIA, url.pathname.slice(mediaPath.length));
  }
  if (
    url.pathname.startsWith("/demo/") &&
    !/^\/demo\/(?:assets|avatars|media)(?:\/|$)/.test(url.pathname) &&
    !url.pathname.split("/").at(-1).includes(".") &&
    // Browsers' script requests carry Sec-Fetch-Dest; link-preview fetchers often send no HTML Accept.
    (request.headers.get("Accept")?.includes("text/html") || !request.headers.has("Sec-Fetch-Dest"))
  ) {
    // Keep conditional headers for 304s, but not a range of the deep link.
    const shell = new Request(new URL("/demo/", url), request);
    shell.headers.delete("Range");
    shell.headers.delete("If-Range");
    return env.ASSETS.fetch(shell);
  }
  return new Response(null, { status: 404 });
}

/**
 * The widths the web client asks a picture for (web/src/pictures.ts), which
 * demo/prepare-media.ts makes as WebP copies beside each poster and backdrop.
 */
const pictureWidths = [240, 480, 720, 1080, 1280, 1920];
const picture = /\.(?:jpe?g|png|webp)$/i;

/**
 * The prepared copy of picture `key` that `?width=` asks for: the narrowest at
 * least that wide, as the server rounds up (crates/metadata/src/resize.rs).
 * None when no width, a malformed one or one past the widest is asked, or
 * `key` isn't a picture.
 */
function sizedKey(key, width) {
  if (!width || !/^\d{1,5}$/.test(width) || !picture.test(key)) return undefined;
  const size = pictureWidths.find((each) => each >= Number(width));
  return size && Number(width) > 0 ? `${key.replace(picture, "")}.w${size}.webp` : undefined;
}

async function serveMedia(request, bucket, encodedKey) {
  let key;
  try {
    key = decodeURIComponent(encodedKey);
  } catch {
    return new Response(null, { status: 400 });
  }
  if (!key) return new Response(null, { status: 404 });
  const range = !request.headers.has("If-Range") && request.headers.has("Range") ? request.headers : undefined;
  // A copy not uploaded yet falls back to the whole picture.
  const sized = sizedKey(key, new URL(request.url).searchParams.get("width"));
  const object =
    (sized && (await lookUp(request, bucket, sized, range))) || (await lookUp(request, bucket, key, range));
  if (object instanceof Response) return object;
  if (!object) return new Response(null, { status: 404 });

  const headers = new Headers();
  object.writeHttpMetadata(headers);
  headers.set("ETag", object.httpEtag);
  headers.set("Accept-Ranges", "bytes");
  headers.set("Last-Modified", object.uploaded.toUTCString());
  headers.set("Cache-Control", key.endsWith(".json") ? "no-cache" : "public, max-age=86400");
  const tags = request.headers
    .get("If-None-Match")
    ?.split(",")
    .map((tag) => tag.trim().replace(/^W\//, ""));
  if (tags?.some((tag) => tag === "*" || tag === object.httpEtag)) {
    await object.body?.cancel();
    return new Response(null, { status: 304, headers });
  }

  if (range && object.range?.length < object.size) {
    const { offset, length } = object.range;
    headers.set("Content-Range", `bytes ${offset}-${offset + length - 1}/${object.size}`);
    headers.set("Content-Length", String(length));
    return new Response(object.body, { status: 206, headers });
  }
  headers.set("Content-Length", String(object.size));
  return new Response(object.body ?? null, { headers });
}

/** `key`'s object (only its metadata for HEAD), a 416 for a range past its end, or none. */
async function lookUp(request, bucket, key, range) {
  try {
    return request.method === "HEAD" ? await bucket.head(key) : await bucket.get(key, { range });
  } catch (error) {
    if (!range || !(error instanceof Error) || !error.message.endsWith("(10039)")) throw error;
    const whole = await bucket.head(key);
    return whole && new Response(null, { status: 416, headers: { "Content-Range": `bytes */${whole.size}` } });
  }
}
