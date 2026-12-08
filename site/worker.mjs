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
    const response = await env.ASSETS.fetch(shell);
    // Static assets answer /demo/ itself; its deep links share the shell and stay unindexed.
    if (url.pathname === "/demo/") return response;
    const unindexed = new Response(response.body, response);
    unindexed.headers.set("X-Robots-Tag", "noindex");
    return unindexed;
  }
  return new Response(null, { status: 404 });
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
  let object;
  try {
    object = request.method === "HEAD" ? await bucket.head(key) : await bucket.get(key, { range });
  } catch (error) {
    if (!range || !(error instanceof Error) || !error.message.endsWith("(10039)")) throw error;
    const whole = await bucket.head(key);
    return whole
      ? new Response(null, { status: 416, headers: { "Content-Range": `bytes */${whole.size}` } })
      : new Response(null, { status: 404 });
  }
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
