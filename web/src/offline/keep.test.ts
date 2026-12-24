import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { describe, expect, it, onTestFinished, vi } from "vitest";
import {
  answerFile,
  answerPage,
  ask,
  cacheFor,
  dropOthers,
  handles,
  jellyfins,
  keepBuild,
  offlineMark,
  reached,
  type Build,
  type Place,
} from "./keep";

const origin = "https://bosh.example";
const boshPage = `<!doctype html><html lang="en"><head><title>Bosh</title></head><body></body></html>`;
/** A redirect, as a worker sees one: unfollowed, and saying nothing of where. */
const redirect = () => ({ type: "opaqueredirect", status: 0, headers: new Headers() }) as Response;
const build: Build = { version: "b2", files: ["/index.html", "/theme.js", "/assets/index-abc.js"] };

/** The Cache API, in memory: by address. */
class Kept implements Partial<Cache> {
  constructor(
    readonly files: Map<string, Response>,
    readonly fetch: (request: Request) => Promise<Response>,
  ) {}
  async addAll(requests: RequestInfo[]) {
    const got = await Promise.all(requests.map((r) => this.fetch(r as Request)));
    if (got.some((answer) => !answer.ok)) throw new TypeError("not all kept");
    got.forEach((answer, i) => this.files.set((requests[i] as Request).url, answer));
  }
  async match(request: RequestInfo | URL) {
    const url = typeof request === "string" ? request : request instanceof URL ? request.href : request.url;
    return this.files.get(url)?.clone();
  }
}

function placeWith(fetch: (request: Request) => Promise<Response>, kept: Record<string, Map<string, Response>> = {}) {
  const caches = {
    open: async (name: string) => new Kept((kept[name] ??= new Map()), fetch) as unknown as Cache,
    keys: async () => Object.keys(kept),
    delete: async (name: string) => delete kept[name],
  } as unknown as CacheStorage;
  const place: Place = { build, caches, fetch, origin };
  return { place, kept };
}

const html = (body: string, init: ResponseInit = {}) =>
  new Response(body, { ...init, headers: { "content-type": "text/html", ...init.headers } });

/** Every file of the build, as the server answers them. */
const server = async (request: Request) => {
  const path = new URL(request.url).pathname;
  if (path === "/index.html")
    return html(boshPage, { headers: { "content-security-policy": "default-src 'self'", "content-length": "1" } });
  return new Response(`file ${path}`, { headers: { "content-type": "text/javascript" } });
};
const down = () => Promise.reject(new TypeError("Failed to fetch"));

/** A navigation, as the browser makes one. */
function opening(path: string): Request {
  const request = new Request(`${origin}${path}`);
  Object.defineProperty(request, "mode", { value: "navigate" });
  return request;
}

async function kept(place: Place) {
  await keepBuild({ ...place, fetch: server });
  return place;
}

describe("what the worker answers for", () => {
  const { place } = placeWith(server);

  it("opens the client's own addresses", () => {
    for (const path of ["/", "/works/abc", "/settings/server", "/libraries/abc", "/search?q=film"]) {
      expect(handles(opening(path), place), path).toBe("page");
    }
  });

  it("passes on a link to the Jellyfin-compatible API, never answering it offline", () => {
    for (const path of ["/Items/abc", "/web/index.html", "/Videos/abc/stream?static=true", "/Search/Hints?api_key=k"]) {
      expect(handles(opening(path), place), path).toBe("server");
    }
  });

  it("knows the Jellyfin-compatible API's addresses as the server does", () => {
    const rust = readFileSync(
      fileURLToPath(import.meta.url).replace(/web\/src\/offline\/keep\.test\.ts$/, "crates/jellyfin/src/lib.rs"),
      "utf8",
    );
    const listed = /const ONLY_JELLYFIN: &\[&str\] = &\[([^\]]*)\]/.exec(rust)?.[1] ?? "";
    const names = [...listed.matchAll(/"([a-z]+)"/g)].map((m) => m[1]!);
    expect(names.length).toBeGreaterThan(20);
    for (const name of names) expect(jellyfins(new URL(`${origin}/${name}`)), name).toBe(true);
    expect(jellyfins(new URL(`${origin}/works/abc`))).toBe(false);
  });

  it("passes on openings of the API and health checks as the network answers, and nothing else of theirs", () => {
    for (const path of ["/api", "/api/v1/me", "/api/v1/play/abc/stream.m3u8", "/health/ready"]) {
      expect(handles(opening(path), place), path).toBe("server");
      expect(handles(new Request(`${origin}${path}`), place), path).toBeNull();
    }
  });

  it("only the build's own files, and nothing else that's fetched", () => {
    expect(handles(new Request(`${origin}/assets/index-abc.js`), place)).toBe("file");
    expect(handles(new Request(`${origin}/theme.js`), place)).toBe("file");
    for (const path of [
      "/assets/other-def.js",
      "/assets/index-abc.js?x=1",
      "/api/v1/works/abc/picture",
      "/Items/abc/Images/Primary",
      "/index.html",
    ]) {
      expect(handles(new Request(`${origin}${path}`), place), path).toBeNull();
    }
    expect(handles(new Request(`https://elsewhere.example/theme.js`), place)).toBeNull();
    expect(handles(new Request(`${origin}/theme.js`, { method: "POST" }), place)).toBeNull();
  });
});

describe("whether Bosh was had", () => {
  it("isn't with a proxy's error", () => {
    expect(reached(Response.error())).toBe(false);
    for (const status of [500, 502, 503, 504]) {
      expect(reached(html("<h1>Bad Gateway</h1>", { status })), `${status}`).toBe(false);
    }
  });

  it("is with anything else at its address, passed on as it is", () => {
    expect(reached(html(boshPage))).toBe(true);
    // A sign-in proxy's redirect (as a worker sees one: unfollowed) and password.
    expect(reached(redirect())).toBe(true);
    expect(reached(html("Sign in", { status: 401, headers: { "www-authenticate": "Basic" } }))).toBe(true);
    // Another app the proxy serves beside Bosh, the API's answers, media.
    expect(reached(html("<title>Grafana</title>"))).toBe(true);
    expect(reached(new Response("{}", { headers: { "content-type": "application/json" } }))).toBe(true);
    expect(reached(new Response("video", { headers: { "content-type": "video/mp4" } }))).toBe(true);
    expect(reached(new Response("{}", { status: 404, headers: { "content-type": "application/json" } }))).toBe(true);
  });
});

/** A proxy with no such page as is opened, whose answer for Bosh's own address has `headers`. */
const beside = (headers: Record<string, string>) => async (request: Request) =>
  new URL(request.url).pathname === "/api/v1/server"
    ? new Response("{}", { status: headers["X-Request-Id"] ? 200 : 404, headers })
    : html("nope", { status: 404 });

describe("opening a page", () => {
  it("is the server's own page while it answers", async () => {
    const { place } = placeWith(server);
    await kept(place);
    const answer = await answerPage(opening("/works/abc"), {
      ...place,
      fetch: async () => html(`${boshPage}<!-- new -->`),
    });
    const text = await answer.text();
    expect(text).toContain("<!-- new -->");
    expect(text).not.toContain(offlineMark);
  });

  it("is the kept page, marked offline, when Bosh can't be had", async () => {
    const { place } = placeWith(server);
    await kept(place);
    const answers: Array<() => Promise<Response>> = [
      down,
      async () => html("<h1>502 Bad Gateway</h1>", { status: 502 }),
    ];
    for (const answer of answers) {
      const page = await answerPage(opening("/works/abc"), { ...place, fetch: answer });
      expect(page.status).toBe(200);
      const text = await page.text();
      expect(text).toContain(`<html ${offlineMark}="" lang="en">`);
      // Its policy kept, its length not the bytes' as they came.
      expect(page.headers.get("content-security-policy")).toBe("default-src 'self'");
      expect(page.headers.get("content-length")).not.toBe("1");
    }
  });

  it("doesn't wait long on a weak signal", async () => {
    vi.useFakeTimers();
    try {
      const { place } = placeWith(server);
      await kept(place);
      const never = () => new Promise<Response>(() => {});
      const page = answerPage(opening("/"), { ...place, fetch: never }, 5_000);
      await vi.advanceTimersByTimeAsync(5_000);
      expect(await (await page).text()).toContain(offlineMark);
    } finally {
      vi.useRealTimers();
    }
  });

  it("passes on a sign-in proxy's redirect, and what else answers at its address", async () => {
    const { place } = placeWith(server);
    await kept(place);
    const answer = await answerPage(opening("/"), { ...place, fetch: async () => redirect() });
    expect(answer.type).toBe("opaqueredirect");
    const missing = await answerPage(opening("/grafana/x"), {
      ...place,
      fetch: beside({ "X-Request-Id": "r1" }),
    });
    expect(missing.status).toBe(404);
    expect(place.offlineAt).toBeUndefined();
  });

  it("is the kept page where a proxy says there's no such page and Bosh doesn't answer", async () => {
    const { place } = placeWith(server);
    await kept(place);
    // The proxy's own page for Bosh's address too.
    const gone = await answerPage(opening("/works/abc"), { ...place, fetch: beside({}) });
    expect(await gone.text()).toContain(offlineMark);
    // Nor where the proxy gives its page for Bosh's own address an id.
    const down = (own: Response) => ({
      ...place,
      fetch: async (request: Request) =>
        new URL(request.url).pathname === "/api/v1/server" ? own : html("nope", { status: 404 }),
    });
    const gateway = html("Bad gateway", { status: 502, headers: { "X-Request-Id": "r1" } });
    expect(await (await answerPage(opening("/works/abc"), down(gateway))).text()).toContain(offlineMark);
    // Another app's page is passed on with Bosh, however it answers, or a sign-in in front of it, there.
    for (const own of [
      new Response(JSON.stringify({ version: "1.0.0" })),
      new Response(JSON.stringify({ code: "busy", message: "Later." }), { status: 503 }),
      html("Sign in", { status: 401 }),
      Object.defineProperty(new Response(null), "status", { value: 0 }),
    ])
      expect(await (await answerPage(opening("/grafana/x"), down(own))).text()).toBe("nope");
    // A page Bosh itself says isn't there is passed on, and Bosh isn't asked.
    const fetch = vi.fn(async () => html("nope", { status: 404, headers: { "X-Request-Id": "r1" } }));
    expect((await answerPage(opening("/works/abc"), { ...place, fetch })).status).toBe(404);
    expect(fetch).toHaveBeenCalledOnce();
  });

  it("is the browser's own early request, where it made one", async () => {
    const { place } = placeWith(server);
    const fetch = vi.fn(server);
    const early = ask(opening("/"), { ...place, fetch }, Promise.resolve(html("early")));
    expect(await (await answerPage(opening("/"), { ...place, fetch }, 5_000, early)).text()).toBe("early");
    expect(fetch).not.toHaveBeenCalled();
    // A preload that failed is asked again.
    const again = ask(opening("/"), { ...place, fetch }, Promise.reject(new TypeError("aborted")));
    expect((await again).ok).toBe(true);
  });

  it("is what the network says when nothing is kept yet, however long it takes", async () => {
    const { place } = placeWith(server);
    const answer = await answerPage(opening("/"), { ...place, fetch: async () => html("bad", { status: 502 }) });
    expect(answer.status).toBe(502);
    expect((await answerPage(opening("/"), { ...place, fetch: down })).type).toBe("error");
    vi.useFakeTimers();
    onTestFinished(() => void vi.useRealTimers());
    let resolve = (_: Response) => {};
    const slow = () => new Promise<Response>((done) => (resolve = done));
    const waiting = answerPage(opening("/"), { ...place, fetch: slow }, 10);
    // Long past how long it's waited for.
    await vi.advanceTimersByTimeAsync(60_000);
    resolve(html("slow"));
    expect(await (await waiting).text()).toBe("slow");
  });
});

describe("the build's files", () => {
  it("are kept whole or not at all", async () => {
    const { place, kept } = placeWith(server);
    await keepBuild(place);
    expect([...(kept[cacheFor(build)]?.keys() ?? [])]).toEqual(build.files.map((path) => `${origin}${path}`));

    const { place: failing, kept: none } = placeWith(async (request) =>
      request.url.endsWith(".js") ? new Response("gone", { status: 404 }) : server(request),
    );
    await expect(keepBuild(failing)).rejects.toThrow();
    expect(none[cacheFor(build)]?.size ?? 0).toBe(0);
  });

  it("come from the kept build when they're named by their contents", async () => {
    const fetch = vi.fn(server);
    const { place } = placeWith(fetch);
    await kept(place);
    fetch.mockClear();
    const answer = await answerFile(new Request(`${origin}/assets/index-abc.js`), { ...place, fetch });
    expect(await answer.text()).toBe("file /assets/index-abc.js");
    expect(fetch).not.toHaveBeenCalled();
  });

  it("come from the server while it answers, else as kept", async () => {
    const { place } = placeWith(server);
    await kept(place);
    const theme = new Request(`${origin}/theme.js`);
    const fresh = await answerFile(theme, { ...place, fetch: async () => new Response("new theme") });
    expect(await fresh.text()).toBe("new theme");
    expect(await (await answerFile(theme, { ...place, fetch: down })).text()).toBe("file /theme.js");
    const proxy = async () => new Response("bad gateway", { status: 502 });
    expect(await (await answerFile(theme, { ...place, fetch: proxy })).text()).toBe("file /theme.js");
  });

  it("come from what's kept first just after a page opened offline", async () => {
    const { place } = placeWith(server);
    await kept(place);
    const never = vi.fn(() => new Promise<Response>(() => {}));
    const offline = { ...place, fetch: never };
    await answerPage(opening("/"), offline, 10);
    expect(offline.offlineAt).toBeDefined();
    expect(await (await answerFile(new Request(`${origin}/theme.js`), offline)).text()).toBe("file /theme.js");
  });
});

describe("a new build", () => {
  it("drops the builds before it once it takes over, and nothing else", async () => {
    const { place, kept } = placeWith(server, {
      [cacheFor({ version: "b1", files: [] })]: new Map(),
      [cacheFor(build)]: new Map(),
      "someone-else": new Map(),
    });
    await dropOthers(place);
    expect(Object.keys(kept).sort()).toEqual([cacheFor(build), "someone-else"].sort());
  });
});
