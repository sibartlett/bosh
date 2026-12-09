import { readFileSync } from "node:fs";
import { describe, expect, it, vi } from "vitest";
import {
  answerFile,
  answerPage,
  cacheFor,
  dropOthers,
  handles,
  judge,
  keepBuild,
  offlineMark,
  pageMark,
  type Build,
  type Place,
} from "./keep";

const origin = "https://bosh.example";
const boshPage = `<!doctype html><html lang="en"><head><meta name="application-name" content="Bosh" /></head><body></body></html>`;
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
    for (const path of ["/", "/works/abc", "/settings/server", "/Items/abc"]) {
      expect(handles(opening(path), place), path).toBe("page");
    }
  });

  it("never the API, its streams or the health checks", () => {
    for (const path of ["/api", "/api/v1/me", "/api/v1/play/abc/stream.m3u8", "/health/ready"]) {
      expect(handles(opening(path), place), path).toBeNull();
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
  it("is its own page", async () => {
    expect(await judge(html(boshPage))).toBe("bosh");
    expect(boshPage).toMatch(pageMark);
    // The page as built carries what marks it.
    expect(readFileSync("index.html", "utf8")).toMatch(pageMark);
  });

  it("isn't with no answer, a proxy's error, a redirect or someone else's page", async () => {
    expect(await judge(null)).toBe("unreached");
    expect(await judge(Response.error())).toBe("unreached");
    for (const status of [500, 502, 503, 504]) {
      expect(await judge(html("<h1>Bad Gateway</h1>", { status })), `${status}`).toBe("unreached");
    }
    expect(await judge(new Response(null, { status: 302, headers: { location: "http://portal.example/" } }))).toBe(
      "unreached",
    );
    const redirect = { type: "opaqueredirect", status: 0, headers: new Headers() } as Response;
    expect(await judge(redirect)).toBe("unreached");
    // A train's Wi-Fi sign-in, at Bosh's address.
    expect(await judge(html("<title>Welcome aboard</title>"))).toBe("unreached");
    expect(await judge(html("<h1>Not Found</h1>", { status: 404 }))).toBe("unreached");
  });

  it("passes on what isn't a page, and a proxy asking for its password", async () => {
    const json = new Response("{}", { headers: { "content-type": "application/json" } });
    expect(await judge(json)).toBe("other");
    expect(await judge(new Response("video", { headers: { "content-type": "video/mp4" } }))).toBe("other");
    expect(await judge(html("Sign in", { status: 401, headers: { "www-authenticate": "Basic" } }))).toBe("other");
  });
});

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
      async () => html("<title>Captive portal</title>"),
      async () => new Response(null, { status: 307, headers: { location: "http://portal.example/" } }),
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

  it("is what the network said when nothing is kept yet", async () => {
    const { place } = placeWith(server);
    const answer = await answerPage(opening("/"), { ...place, fetch: async () => html("bad", { status: 502 }) });
    expect(answer.status).toBe(502);
    expect((await answerPage(opening("/"), { ...place, fetch: down })).type).toBe("error");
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
