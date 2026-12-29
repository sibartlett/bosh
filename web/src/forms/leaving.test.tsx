// A form left while it saves (specs/web.md#administration): what was saved
// is saved, and listed, but nobody is brought back to it.
import { act, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { pages } from "../ahead";
import {
  closeForms,
  focused,
  goElsewhere,
  held,
  mail,
  ok,
  openForms,
  plexServer,
  press,
  sd,
  signedIn,
  smtp,
  type,
  type Answer,
} from "./testing";
import { choicesFor } from "../movingIn/data";
import { connectionsQuery } from "../settings/tmdb";
import { minutes, move, run } from "../movingIn/testing";
import { at, settled, start, type Route } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

beforeEach(openForms);
afterEach(closeForms);

const film = { id: "l2", name: "Films", kind: "movies", language: "en", country: "GB", locations: [] };
const provider = {
  id: "c-xt",
  integration: "m3u",
  name: "Northwind",
  channels: 12,
  groups: 2,
  choosing: false,
  in_use: [],
  refresh_hours: 24,
};
const uk = { id: "g1", name: "UK Sport", channels: 12, chosen: true, suggested: true };
const tuner = {
  id: "t1",
  integration: "hdhomerun",
  name: "Den tuner",
  tuner: true,
  channels: 1,
  groups: 0,
  in_use: [],
  refresh_hours: 24,
};
const bbc = { id: "ch1", name: "BBC One", number: "1.1", group: null, guide: null, guide_channel: null, set: [] };
const ntfy = { service: "ntfy", revision: 1, connected: false, configured: true, paused: false, audience: "off" };
const plexSignedIn = { signed_in: true, account: "sam@plex" };

const stopped = move({ state: "stopped", signed_in: true, run: run({ ended: minutes(40) }) });

const plexToken = async () => {
  await type("Plex server address", "192.168.1.20:32400");
  await type("Plex token", "token");
};
const library = async () => {
  await screen.findByLabelText("Country");
  await type("Name", "Films");
  await press("Add a folder");
  await press("Use this folder");
};

/** Each form that goes somewhere once it saves, and the list it belongs to. */
const saves: {
  form: string;
  path: string;
  fill: () => Promise<void>;
  send: string | RegExp;
  route: string;
  /** What else its page asks for. */
  has?: Record<string, Route>;
  answer: Answer;
  /** What's read again on the page gone to; the mail server is put in its list as it's answered, tested below. */
  list?: string;
  /** Nothing is typed in it, or, as the mail server's once it's saved, its page has no form. */
  untyped?: boolean;
  after: string;
}[] = [
  {
    form: "mail server",
    path: "/settings/connections/smtp",
    fill: mail,
    send: "Test and save",
    route: "POST /api/v1/connections",
    answer: { status: 201, body: { connection: smtp, facts: [] } },
    untyped: true,
    after: "/settings/connections/smtp",
  },
  {
    form: "add a Live TV source",
    path: "/settings/live-tv/providers/new/m3u",
    fill: () => type("Playlist address", "http://line.example.tv/list.m3u"),
    send: "Add",
    route: "POST /api/v1/live/providers",
    answer: { status: 201, body: { provider, facts: [] } },
    list: "GET /api/v1/live/groups",
    after: "/settings/live-tv",
  },
  {
    form: "add a library",
    path: "/settings/libraries/new",
    fill: library,
    send: "Add library",
    route: "POST /api/v1/libraries",
    answer: { status: 201, body: film },
    list: "GET /api/v1/libraries",
    after: "/settings/libraries",
  },
  {
    form: "Schedules Direct",
    path: "/settings/live-tv/guides/sd",
    fill: async () => {
      await type("Schedules Direct user name", "sam.b");
      await type("Password", "secret");
    },
    send: "Sign in",
    route: "POST /api/v1/connections",
    answer: { status: 201, body: { connection: sd, facts: [] } },
    list: "GET /api/v1/live/groups",
    after: "/settings/live-tv/guides/sd/lineups",
  },
  {
    form: "a large source's channels",
    path: "/settings/live-tv/providers/c-xt/choose",
    fill: () => type("Find a region or group", "UK"),
    send: "Show 12 channels",
    route: "PUT /api/v1/live/providers/c-xt/choice",
    has: {
      "GET /api/v1/live/providers": ok({ items: [provider] }),
      "GET /api/v1/live/providers/c-xt/choice": ok({ regions: [{ region: "GB", channels: 12, groups: [uk] }] }),
    },
    answer: { status: 204 },
    list: "GET /api/v1/live/groups",
    after: "/settings/live-tv",
  },
  {
    form: "Schedules Direct's matching",
    path: "/settings/live-tv/guides/sd/match",
    fill: async () => void (await screen.findByText("1.1 BBC One")),
    send: "Save and fetch the guide",
    route: "POST /api/v1/live/guides/c-sd/refresh",
    has: {
      "GET /api/v1/connections": ok({ items: [sd] }),
      "GET /api/v1/connections/c-sd/schedules-direct/stations": ok({ items: [] }),
      "GET /api/v1/live/providers": ok({ items: [tuner] }),
      "GET /api/v1/live/lineup": ok({ items: [bbc], total: 1 }),
    },
    answer: { status: 204 },
    list: "GET /api/v1/live/groups",
    untyped: true,
    after: "/settings/live-tv/guides",
  },
  {
    form: "Schedules Direct's guide, with no tuner to match",
    path: "/settings/live-tv/guides/sd/match",
    fill: async () => {},
    send: "Fetch the guide",
    route: "POST /api/v1/live/guides/c-sd/refresh",
    has: {
      "GET /api/v1/connections": ok({ items: [sd] }),
      "GET /api/v1/connections/c-sd/schedules-direct/stations": ok({ items: [] }),
    },
    answer: { status: 204 },
    list: "GET /api/v1/live/groups",
    untyped: true,
    after: "/settings/live-tv/guides",
  },
  {
    form: "add a notification service",
    path: "/settings/notifications/new/ntfy",
    fill: () => type("ntfy server address (HTTPS)", "https://ntfy.example.com"),
    send: "Add",
    route: "PUT /api/v1/server/notifications",
    has: { "GET /api/v1/server/notifications": ok([]) },
    answer: { status: 200, body: ntfy },
    after: "/settings/notifications",
  },
  {
    form: "sign in to move in, in Plex's window",
    path: "/settings/moving-in",
    fill: async () => {},
    send: "Sign in with Plex",
    route: "POST /api/v1/moving-in/plex/sign-in",
    answer: { status: 200, body: { url: "https://app.plex.tv/auth" } },
    untyped: true,
    after: "/settings/moving-in/connect",
  },
  {
    form: "sign in to move in, with a token",
    path: "/settings/moving-in/connect/token",
    fill: plexToken,
    send: "Connect",
    route: "POST /api/v1/moving-in/plex/sign-in",
    answer: { status: 200, body: plexSignedIn },
    after: "/settings/moving-in/server",
  },
  {
    form: "choose the server to move in",
    path: "/settings/moving-in/server",
    fill: () => type(/DS920.* address/, "192.168.1.20:32400"),
    send: "Continue with DS920",
    route: "POST /api/v1/moving-in/plex/server",
    has: {
      "GET /api/v1/moving-in/plex/sign-in": ok(plexSignedIn),
      "GET /api/v1/moving-in/plex/plan": ok({ ready: false, checks: {} }),
    },
    answer: { status: 200, body: plexServer },
    after: "/settings/moving-in/plan/libraries",
  },
  {
    form: "start the move",
    path: "/settings/moving-in/plan/check",
    fill: async () => {},
    send: "Move in now",
    route: "POST /api/v1/moving-in/plex/start",
    has: {
      "GET /api/v1/moving-in/plex/sign-in": ok({ ...plexSignedIn, server: plexServer }),
      "GET /api/v1/moving-in/plex/plan": ok({
        ready: true,
        checks: {},
        plan: { server: plexServer, found: {}, friends: 0, libraries: [], people: [] },
      }),
    },
    answer: { status: 202, body: { run: "r1" } },
    list: "GET /api/v1/moving-in/plex",
    untyped: true,
    after: "/settings/moving-in",
  },
  {
    form: "pick the move up",
    path: "/settings/moving-in/again",
    fill: async () => {},
    send: "Pick up",
    route: "POST /api/v1/moving-in/plex/start",
    has: {
      "GET /api/v1/moving-in/plex/sign-in": ok({ ...plexSignedIn, server: plexServer }),
      "GET /api/v1/moving-in/plex": ok(stopped),
    },
    answer: { status: 202, body: { run: "r1" } },
    list: "GET /api/v1/moving-in/plex",
    untyped: true,
    after: "/settings/moving-in",
  },
];

/** The connections, with the one a save adds once it's answered, and Plex signed in to by then. */
function listedOnce(it: ReturnType<typeof held>, answer: Answer): Record<string, Route> {
  const { connection, signed_in } = (answer.body ?? {}) as { connection?: unknown; signed_in?: true };
  return {
    "GET /api/v1/moving-in/plex/sign-in": () => ({
      status: 200,
      body: signed_in && it.answered() ? answer.body : { signed_in: false },
    }),
    "GET /api/v1/connections": () => ({
      status: 200,
      body: { items: connection && it.answered() ? [connection] : [] },
    }),
  };
}

describe.each(saves)("left while it saves: $form", ({ path, fill, send, route, has, answer, list }) => {
  const saving = async () => {
    const it = held();
    const asked = signedIn({ [route]: it.route, ...listedOnce(it, answer), ...has });
    const { client } = start("/settings/users");
    await screen.findByRole("heading", { level: 1, name: "Users" });
    act(() => at.navigate(path));
    await fill();
    await press(send);
    await it.sent();
    return { ...it, asked, client };
  };

  test("by Back, it brings nobody back, and what lists it is read again", async () => {
    const it = await saving();
    act(() => at.go(-1));
    await screen.findByRole("heading", { level: 1, name: "Users" });
    await waitFor(() => expect(it.client.isFetching()).toBe(0));
    const before = focused();
    const reads = () => it.asked.filter((s) => s.route === list).length;
    const read = reads();
    const visited = at.visited.length;
    await it.answer(answer);
    await settled(it.client);
    expect(at.current).toBe("/settings/users");
    expect(at.visited).toHaveLength(visited);
    expect(focused()).toBe(before);
    expect(screen.queryByText(/^Added|connected\.$|^Signed in/)).toBeNull();
    if (list) expect(reads()).toBeGreaterThan(read);
  });
});

test.each(saves)("stayed for, it goes on: $form", async ({ path, fill, send, route, has, answer, after }) => {
  const it = held();
  signedIn({ [route]: it.route, ...listedOnce(it, answer), ...has });
  start(path);
  await fill();
  await press(send);
  await it.answer(answer);
  await waitFor(() => expect(at.current).toBe(after));
});

test.each(saves.filter((s) => !s.untyped))(
  "left and opened again, the first save leaves the new form alone: $form",
  async ({ path, fill, send, route, has, answer, after }) => {
    const it = held();
    signedIn({ [route]: it.route, "PATCH /api/v1/connections/c-sd": it.route, ...listedOnce(it, answer), ...has });
    const { client } = start(path);
    await fill();
    await press(send);
    await it.sent();
    act(() => at.navigate("/settings/users"));
    await screen.findByRole("heading", { level: 1, name: "Users" });
    act(() => at.go(-1));
    await fill();
    const page = within(screen.getByRole("main"));
    const box = page.queryAllByRole<HTMLInputElement>("textbox").at(-1) ?? page.getByRole("searchbox");
    const typed = box.value;
    act(() => box.focus());
    await it.answer(answer);
    await settled(client);
    expect(at.current).toBe(path);
    expect(box.isConnected && box.value).toBe(typed);
    expect(focused()).toBe(box);
    // Its own save, stayed for, goes where it always did.
    await press(send);
    await it.answer(answer);
    await waitFor(() => expect(at.current).toBe(after));
  },
);

test("the mail server saved after its form was left is shown when the page is opened again", async () => {
  const it = held();
  let items: unknown[] = [];
  signedIn({
    "POST /api/v1/connections": it.route,
    "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
  });
  const { client } = start("/settings/connections/smtp");
  await mail();
  await press("Test and save");
  await it.sent();
  act(() => at.navigate("/settings/connections"));
  await screen.findByRole("heading", { level: 1, name: "Connections" });
  items = [smtp];
  await it.answer({ status: 201, body: { connection: smtp, facts: [] } });
  await settled(client);
  expect(at.current).toBe("/settings/connections");
  expect(await screen.findByRole("link", { name: "Manage mail server" })).toBeTruthy();
});

test("the mail server's replacement, left by Back and opened again, stays open when the first is saved", async () => {
  const it = held();
  signedIn({
    "PATCH /api/v1/connections/mail": it.route,
    "GET /api/v1/connections": ok({ items: [smtp] }),
  });
  const { client } = start("/settings/connections/smtp");
  const replace = async () => {
    await userEvent.click(await screen.findByRole("link", { name: "Replace…" }));
    await type("Username", "user");
    await type("Password", "pass");
  };
  await replace();
  await press("Test and save");
  await it.sent();
  act(() => at.go(-1));
  await replace();
  await it.answer({ status: 200, body: { connection: smtp, facts: [] } });
  await settled(client);
  expect(at.current).toBe("/settings/connections/smtp/edit");
  expect(screen.getByLabelText<HTMLInputElement>("Username").value).toBe("user");
});

test.each([false, true])("the mail server's page says it's connected, listed early or not: %s", async (early) => {
  const it = held();
  let items: unknown[] = [];
  signedIn({
    "POST /api/v1/connections": it.route,
    "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
  });
  const { client } = start("/settings/connections/smtp");
  await mail();
  await press("Test and save");
  await it.sent();
  items = [smtp];
  if (early) {
    // As the event stream does: the form goes, but the person hasn't.
    await act(() => client.invalidateQueries({ queryKey: ["settings", "connections"] }));
    await screen.findByRole("button", { name: "Test connection" });
  }
  await it.answer({ status: 201, body: { connection: smtp, facts: [] } });
  expect(await screen.findByText("Mail server connected.")).toBeTruthy();
  expect(at.current).toBe("/settings/connections/smtp");
  expect(focused()).toBe(screen.getByRole("button", { name: "Test connection" }));
});

test("a mail server another person adds after this one's was refused takes no focus", async () => {
  const it = held();
  let items: unknown[] = [];
  signedIn({
    "POST /api/v1/connections": it.route,
    "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
  });
  const { client } = start("/settings/connections/smtp");
  await mail();
  await press("Test and save");
  await it.answer({ status: 500, body: { code: "internal", message: "Something went wrong." } });
  await settled(client);
  const elsewhere = goElsewhere();
  items = [smtp];
  await act(() => client.invalidateQueries({ queryKey: ["settings", "connections"] }));
  await screen.findByRole("button", { name: "Test connection" });
  expect(focused()).toBe(elsewhere);
});

test("another kind of source chosen while one is added keeps its form", async () => {
  const it = held();
  signedIn({ "POST /api/v1/live/providers": it.route });
  const { client } = start("/settings/live-tv/providers/new/m3u");
  await type("Playlist address", "http://line.example.tv/list.m3u");
  await press("Add");
  await it.sent();
  await userEvent.click(screen.getByRole("radio", { name: /Xtream/ }));
  await type("User name", "sam");
  await it.answer({ status: 201, body: { provider, facts: [] } });
  await settled(client);
  expect(at.current).toBe("/settings/live-tv/providers/new/xtream");
  expect(screen.getByLabelText<HTMLInputElement>("User name").value).toBe("sam");
});

test("a notification service listed before its save is answered still goes on to its list", async () => {
  const it = held();
  let listed: unknown[] = [];
  signedIn({
    "PUT /api/v1/server/notifications": it.route,
    "GET /api/v1/server/notifications": () => ({ status: 200, body: listed }),
  });
  const { client } = start("/settings/notifications/new/ntfy");
  await type("ntfy server address (HTTPS)", "https://ntfy.example.com");
  await press("Add");
  await it.sent();
  listed = [ntfy];
  // As the event stream does: the form goes, but the person hasn't.
  await act(() => client.invalidateQueries({ queryKey: ["notification-services"] }));
  await waitFor(() => expect(screen.queryByRole("button", { name: "Add" })).toBeNull());
  await it.answer({ status: 200, body: ntfy });
  await waitFor(() => expect(at.current).toBe("/settings/notifications"));
  expect(at.visited).toEqual(["/settings/notifications/new/ntfy", "/settings/notifications"]);
});

test("the server chosen to move in is known of, and the choices are its own, though its page was left", async () => {
  const it = held();
  choicesFor("before");
  signedIn({
    "POST /api/v1/moving-in/plex/server": it.route,
    "GET /api/v1/moving-in/plex/sign-in": () => ({
      status: 200,
      body: { ...plexSignedIn, server: it.answered() ? plexServer : null },
    }),
  });
  const { client } = start("/settings/moving-in/server");
  await type(/DS920.* address/, "192.168.1.20:32400");
  await press("Continue with DS920");
  await it.sent();
  act(() => at.navigate("/settings/moving-in"));
  await screen.findByRole("button", { name: "Sign in with Plex" });
  await waitFor(() => expect(client.isFetching()).toBe(0));
  await it.answer({ status: 200, body: plexServer });
  await settled(client);
  expect(at.current).toBe("/settings/moving-in");
  expect(screen.getByRole("link", { name: "Carry on choosing" })).toBeTruthy();
  expect(JSON.parse(sessionStorage.getItem("bosh-moving-in")!)).toMatchObject({ server: "m1" });
});

test.each([false, true])(
  "the mail server disconnected after its page was left brings nobody back, listed as gone early or not: %s",
  async (early) => {
    const it = held();
    let items: unknown[] = [smtp];
    signedIn({
      "DELETE /api/v1/connections/mail": it.route,
      "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
    });
    const { client } = start("/settings/users");
    await screen.findByRole("heading", { level: 1, name: "Users" });
    act(() => at.navigate("/settings/connections/smtp"));
    await press("Disconnect…");
    await press("Disconnect");
    await it.sent();
    items = [];
    if (early) {
      await act(() => client.invalidateQueries({ queryKey: connectionsQuery.queryKey }));
      expect(await screen.findByLabelText("SMTP server")).toBeTruthy();
    }
    act(() => at.go(-1));
    await screen.findByRole("heading", { level: 1, name: "Users" });
    const visited = at.visited.length;
    await it.answer({ status: 204 });
    await settled(client);
    expect(at.current).toBe("/settings/users");
    expect(at.visited).toHaveLength(visited);
    // It's gone when they come back.
    act(() => at.navigate("/settings/connections/smtp"));
    expect(await screen.findByLabelText("SMTP server")).toBeTruthy();
  },
);
