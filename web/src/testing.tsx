// What the client's tests share: a server answering from a list of
// routes, and the client started at an address.
import { onlineManager, QueryClientProvider, type QueryClient } from "@tanstack/react-query";
import { act, render, screen, waitFor, type RenderOptions } from "@testing-library/react";
import { Fragment, StrictMode, useLayoutEffect } from "react";
import { expect, onTestFinished, vi } from "vitest";
import { MemoryRouter, useLocation, useNavigate, type NavigateOptions } from "react-router";
import { App } from "./App";
import { i18n } from "./i18n";
import { forgetPins } from "./live/guide/pins";
import { forgetPage } from "./player/layer";
import { newQueryClient } from "./queries";
import { forgetRemote } from "./remote/socket";
import { forgetTakenUp, PROFILE, SWITCHED } from "./askedAs";

export type Answer = { status: number; body?: unknown; raw?: string; headers?: Record<string, string> };

export type Handler = (body: unknown, url: URL) => Answer;

/** A route's answer: at once, or once a promise settles (a slow server). */
export type Route = Handler | ((body: unknown, url: URL) => Promise<Answer>);

/** What a title's details always say, saying nothing: its studios, its countries, and what its copies hold. */
export const noFacts = { studios: [], countries: [], formats: { pictures: [], audio: [], audio_description: false } };

/** A server answering `routes` ("METHOD /path", or "METHOD /path/*" for any id last), and what it was sent. */
export function serve(routes: Record<string, Route>) {
  const sent: { route: string; body: unknown; headers: Headers; url: URL }[] = [];
  vi.stubGlobal("fetch", async (input: Request | string, init?: RequestInit) => {
    // The API's client sends a request; a page's own fetch may send an address, which a page resolves against itself.
    const request = typeof input === "string" ? new Request(new URL(input, globalThis.location.href), init) : input;
    const route = `${request.method} ${new URL(request.url).pathname}`;
    const text = await request.text();
    // A file sent as it is (a backup) comes as its text.
    const json = (request.headers.get("Content-Type") ?? "").includes("json") || !request.headers.get("Content-Type");
    const body = text ? (json ? JSON.parse(text) : text) : undefined;
    sent.push({ route, body, headers: request.headers, url: new URL(request.url) });
    const answers = routes[route] ?? routes[route.replace(/[^/]+$/, "*")];
    const answer = (await answers?.(body, new URL(request.url))) ?? {
      status: 404,
      body: { code: "not_found", message: "There's nothing here." },
    };
    return new Response(answer.raw ?? (answer.body === undefined ? null : JSON.stringify(answer.body)), {
      status: answer.status,
      headers: { "Content-Type": "application/json", ...answer.headers },
    });
  });
  return sent;
}

/** Where the client is, as its address bar would show it, and the addresses it has shown since it started. */
export const at: {
  current: string;
  state: unknown;
  /** The history entry's own key. */
  key: string;
  visited: string[];
  navigate: (to: string, options?: NavigateOptions) => void;
  /** Back (-1) or Forward (1) through the history, as the browser's buttons go. */
  go: (delta: number) => void;
} = {
  current: "",
  state: null,
  key: "",
  visited: [],
  navigate: () => {},
  go: () => {},
};

function Where() {
  const location = useLocation();
  // Follows a link from outside the page under test, as one in the shell would.
  const navigate = useNavigate();
  at.navigate = (to, options) => void navigate(to, options);
  at.go = (delta) => void navigate(delta);
  const path = location.pathname + location.search;
  at.current = path;
  at.state = location.state;
  at.key = location.key;
  // Once shown: a render React drops isn't somewhere the client went.
  useLayoutEffect(() => {
    if (at.visited.at(-1) !== path) at.visited.push(path);
  }, [path]);
  return null;
}

/**
 * The client at `path`, with `state` as a link would leave it; `strict`
 * runs it in StrictMode, as `bun run dev` does, effects twice on mount;
 * `reloaded` is the page loaded again at the history's entry with that key.
 */
export function start(
  path = "/",
  {
    strict = false,
    state,
    reloaded,
    onCaughtError,
  }: {
    strict?: boolean;
    state?: unknown;
    reloaded?: string;
    onCaughtError?: RenderOptions["onCaughtError"];
  } = {},
) {
  // A page newly loaded: no socket from a test before, and a stand-in for
  // one unless the test set its own (`remoteSockets`).
  forgetRemote();
  forgetTakenUp();
  forgetPage(reloaded !== undefined);
  forgetPins();
  if (!(globalThis.WebSocket as unknown as { fake?: boolean } | undefined)?.fake) remoteSockets({ answers: true });
  const url = new URL(path, "http://x");
  const Wrap = strict ? StrictMode : Fragment;
  const client = newQueryClient();
  client.setDefaultOptions({ ...client.getDefaultOptions(), queries: { retry: false } });
  at.visited = [];
  // The page goes with its test: a change queued behind another isn't sent to the next test's server.
  onTestFinished(() => client.getMutationCache().clear());
  render(
    <Wrap>
      <QueryClientProvider client={client}>
        <MemoryRouter
          initialEntries={[{ pathname: url.pathname, search: url.search, hash: url.hash, state, key: reloaded }]}
        >
          <App />
          <Where />
        </MemoryRouter>
      </QueryClientProvider>
    </Wrap>,
    { onCaughtError },
  );
  return { client };
}

/**
 * Everything `client` asked for has been answered, and the page drawn with
 * it: what it was going to show, it shows by now. For a check that
 * something doesn't show, once what would have shown it has been asked for.
 */
export async function settled(client: QueryClient) {
  const asking = () => client.isFetching() + client.isMutating();
  do {
    await waitFor(() => expect(asking(), "requests still waiting for an answer").toBe(0));
    // The page hears of an answer from a timer of no length: one set now
    // comes after it, and `act` draws what it changed, which may ask for more.
    await act(() => new Promise((heard) => setTimeout(heard, 0)));
  } while (asking() > 0);
}

/** The next frame drawn: what waited for one, as focus after a dialog does, is done. */
export const nextFrame = () => act(() => new Promise<void>((done) => requestAnimationFrame(() => done())));

/** Names written right to left, for the places that cut a name where it's long. */
export const HEBREW = "המסע הארוך של הילדה";
export const ARABIC = "الرحلة الطويلة إلى المدينة";

/**
 * What in `root` is written right to left in an element laid out left to right: cut there, it loses its beginning
 * rather than its end, and beside other words it can change their order. A choice's own words are the browser's.
 */
export function leftToRight(root: Element): string[] {
  const texts = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  const found: string[] = [];
  while (texts.nextNode()) {
    const { data, parentElement } = texts.currentNode as Text;
    // A face's one or two initials have nothing to cut.
    if (!/[\u0590-\u06ff].{2}/.test(data) || parentElement!.closest("option, .sr-only")) continue;
    const own = parentElement!.closest("bdi, [dir]");
    const directed = own && root.contains(own) && (own.getAttribute("dir") ?? "auto") !== "ltr";
    // Its first letter gives a line of several names the direction of the first.
    const alone = !/ · /.test(own?.textContent ?? "");
    if (!directed || !alone) found.push(data);
  }
  return found;
}

/** The names of a menu's items, in order. */
export function itemNames(menu: HTMLElement): string[] {
  return [...menu.querySelectorAll("button:not(.menu-done):not(.link-button), a")]
    .filter((item) => !item.closest(".card-note"))
    .map((item) => item.querySelector("span")?.firstChild?.textContent ?? item.textContent ?? "");
}

export const me = { account: { id: "a", name: "Sam" }, profile: { id: "p", name: "Sam", role: "owner" } };
/** Another profile of Sam's account. */
export const kid = { ...me, profile: { id: "kid", name: "Kid", role: "member" } };

/** Another administrator of Sam's account, who may do all that Sam may. */
export const alex = { ...me, profile: { id: "alex", name: "Alex", role: "administrator" } };

/** What's said of a change another tab's switch of profile dropped (specs/web.md#two-tabs-one-session). */
export const DROPPED = "Bosh switched to another profile in another tab, so this wasn't saved.";
/** What's said of one a switch made here didn't wait out. */
export const LEFT_BEHIND = "You switched profile before this was done, so some of it wasn't saved.";

/**
 * The session this tab shares with another, over the server `serve` stood
 * in for: whose it is (`who`), which the other tab switches. As the server
 * does, a request naming another profile is refused before anything's
 * done. `done` is each change that was made, and for whom.
 */
export function twoTabs(session: { who: typeof me } = { who: me }) {
  const done: string[] = [];
  const refused: string[] = [];
  let after: { route: string; client: QueryClient; to: typeof me } | null = null;
  let before: string | null = null;
  const answer = globalThis.fetch;
  vi.stubGlobal("fetch", async (request: Request) => {
    const route = `${request.method} ${new URL(request.url).pathname}`;
    if (before === route) {
      before = null;
      session.who = kid;
    }
    const named = request.headers.get(PROFILE);
    if (named && named !== session.who.profile.id) {
      refused.push(route);
      const body = JSON.stringify({ code: SWITCHED, message: "The server can't answer that now. Try again." });
      return new Response(body, { status: 409 });
    }
    // Getting a title ready to play, as its page does after a moment, changes nothing.
    if (request.method !== "GET" && route !== "POST /api/v1/play/ahead")
      done.push(`${session.who.profile.name}: ${route}`);
    // Whose it is as it's asked; `me`, as the test's own route has it.
    const { who } = session;
    const answered = await answer(request);
    if (route === "GET /api/v1/me" && who !== me) return new Response(JSON.stringify(who));
    if (after?.route === route) {
      const { client, to } = after;
      after = null;
      session.who = to;
      await client.invalidateQueries({ queryKey: ["me"] });
    }
    return answered;
  });
  return {
    session,
    done,
    refused,
    /**
     * The other tab switches to `to` (Kid) once the server has done `route`, when
     * it's next asked, and this tab has them before it hears the answer:
     * exactly between that request and what comes after it.
     */
    switchAfter: (route: string, client: QueryClient, to: typeof me = kid) => void (after = { route, client, to }),
    /** The other tab switches to `who`, and this one hears of it. */
    switchTo: async (who: typeof me, client: QueryClient) => {
      session.who = who;
      await act(() => client.invalidateQueries({ queryKey: ["me"] }));
      await screen.findByRole("button", { name: `User menu for ${who.profile.name}` });
    },
    /** The other tab switches to Kid just before `route`, when it's next asked, reaches the server. */
    switchBefore: (route: string) => void (before = route),
  };
}

/**
 * The event stream, stood in for: the streams the client opened (their
 * addresses), and the server's side of the newest one.
 */
export function events() {
  const opened: Stream[] = [];
  class Stream extends EventTarget {
    static readonly CONNECTING = 0;
    static readonly OPEN = 1;
    static readonly CLOSED = 2;
    readyState = 1;
    onerror: ((event: Event) => void) | null = null;
    constructor(readonly url: string) {
      super();
      opened.push(this);
    }
    close() {
      this.readyState = 2;
    }
  }
  vi.stubGlobal("EventSource", Stream);
  let seq = 1000;
  const newest = () => {
    const stream = opened.at(-1);
    if (!stream || stream.readyState === 2) throw new Error("no stream is open");
    return stream;
  };
  return {
    opened,
    /** The last event's id. */
    get seq() {
      return seq;
    },
    /** Sends an event of `name` with `data`, numbered next. */
    send(name: string, data: Record<string, unknown> = {}) {
      seq += 1;
      const event = new MessageEvent(name, { data: JSON.stringify({ seq, ...data }), lastEventId: String(seq) });
      act(() => void newest().dispatchEvent(event));
    },
    /** The browser gives up on the stream, as it does on an answer that isn't one. */
    giveUp() {
      const stream = newest();
      stream.readyState = 2;
      act(() => stream.onerror?.(new Event("error")));
    },
  };
}

/** A stand-in for the remote socket's server side (specs/api.md#remote-control). */
export class FakeSocket {
  static readonly fake = true;
  static readonly CONNECTING = 0;
  static readonly OPEN = 1;
  static readonly CLOSED = 3;
  readyState = 0;
  /** What the client sent, as JSON. */
  sent: Record<string, unknown>[] = [];
  closedWith: number | null = null;
  onopen: ((event: Event) => void) | null = null;
  onmessage: ((event: MessageEvent) => void) | null = null;
  onclose: ((event: CloseEvent) => void) | null = null;
  onerror: ((event: Event) => void) | null = null;
  constructor(
    readonly url: string,
    opened: FakeSocket[],
  ) {
    opened.push(this);
  }
  send(text: string) {
    this.sent.push(JSON.parse(text) as Record<string, unknown>);
  }
  close(code = 1000) {
    this.readyState = 3;
    this.closedWith = code;
  }
  /** The server takes the connection. */
  accept() {
    this.readyState = 1;
    act(() => this.onopen?.(new Event("open")));
  }
  /** The server says `message`. */
  say(message: Record<string, unknown>) {
    act(() => this.onmessage?.(new MessageEvent("message", { data: JSON.stringify(message) })));
  }
  /** The server closes it with `code`. */
  drop(code = 1006) {
    this.readyState = 3;
    act(() => this.onclose?.(new CloseEvent("close", { code })));
  }
}

/**
 * Stands in for WebSocket: the sockets the client opened, newest last.
 * `answers`, each is taken at once and lists no other device, as a server
 * of an account with none does: a test that drives the socket itself
 * leaves it out.
 */
export function remoteSockets({ answers = false }: { answers?: boolean } = {}): FakeSocket[] {
  const opened: FakeSocket[] = [];
  class Socket extends FakeSocket {
    constructor(url: string) {
      super(url, opened);
      if (answers)
        setTimeout(() => {
          if (this.readyState !== 0) return;
          this.accept();
          this.say({ type: "targets", targets: [] });
        }, 0);
    }
  }
  vi.stubGlobal("WebSocket", Socket);
  return opened;
}

/**
 * Words `area:key` as `text` while `check` runs, and redraws the page in
 * them, as a change to another language would (only English is built in);
 * the words are put back after.
 */
export async function inOtherWords(area: string, key: string, text: string, check: () => void | Promise<void>) {
  const before = i18n.getResource("en", area, key) as string;
  try {
    i18n.addResource("en", area, key, text);
    await act(async () => {
      await i18n.changeLanguage("en");
    });
    await check();
  } finally {
    i18n.addResource("en", area, key, before);
    await act(async () => {
      await i18n.changeLanguage("en");
    });
  }
}

/** The one line in a select (DESIGN.md#languages): how many options come before it. */
export function lineBefore(select: HTMLSelectElement): number {
  const lines = select.querySelectorAll("hr");
  expect(lines).toHaveLength(1);
  return [...select.options].findIndex(
    (option) => lines[0]!.compareDocumentPosition(option) & Node.DOCUMENT_POSITION_FOLLOWING,
  );
}

/** Makes this a browser that plays the streams Bosh makes, which jsdom isn't. */
export const playsStreams = () => vi.stubGlobal("MediaSource", { isTypeSupported: () => true });

/** jsdom has no text tracks: one that keeps what it's given, until the test ends. */
export function textTracks() {
  const cues: { text: string; startTime: number; endTime: number }[] = [];
  const track = {
    mode: "disabled",
    addCue: (cue: (typeof cues)[number]) => cues.push(cue),
    removeCue: () => undefined,
  };
  HTMLMediaElement.prototype.addTextTrack = vi.fn(() => track as unknown as TextTrack);
  onTestFinished(() => void delete (HTMLMediaElement.prototype as { addTextTrack?: unknown }).addTextTrack);
  vi.stubGlobal(
    "VTTCue",
    class {
      constructor(
        public startTime: number,
        public endTime: number,
        readonly text: string,
      ) {}
    },
  );
  return { cues, track };
}

/** A frame comes at once, before what it was asked for with is on the page: focus must not count on one. */
export const framesAtOnce = () =>
  vi.stubGlobal("requestAnimationFrame", (frame: FrameRequestCallback) => (frame(0), 0));

export const UNREACHABLE = "Can't reach the server. Check that it's running, then try again.";

/**
 * The connection goes, as the browser hears it: no request gets out. `back`
 * brings it again, and gives anything held meanwhile its chance to be sent.
 */
export function noConnection(client: QueryClient) {
  const others = globalThis.fetch;
  vi.stubGlobal("fetch", (...asked: Parameters<typeof fetch>) =>
    onlineManager.isOnline() ? others(...asked) : Promise.reject(new TypeError("Failed to fetch")),
  );
  onTestFinished(() => onlineManager.setOnline(true));
  act(() => onlineManager.setOnline(false));
  return {
    back: async () => {
      act(() => onlineManager.setOnline(true));
      await settled(client);
    },
  };
}
