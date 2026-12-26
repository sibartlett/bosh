import { cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { at, me, serve, settled, start, type Route } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.account();

vi.mock("hls.js", () => ({ default: class {} }));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});
function signedIn(routes: Record<string, Route> = {}) {
  const stories = [true, false, false].map((read, id) => ({
    read,
    id: id + 1,
    title: "Story " + id,
    body: "Details",
    created_at: new Date().toISOString(),
    link: "/account/sessions",
  }));
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: { ...me, profile: { ...me.profile, main: true } } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/notifications/destinations": () => ({ status: 200, body: [] }),
    "GET /api/v1/notifications": (_, url) => ({
      status: 200,
      body: {
        items: stories.filter((i) => !i.read || url.searchParams.get("unread") !== "true"),
        cutoff: 30,
        unread: stories.filter((i) => !i.read).length,
      },
    }),
    "POST /api/v1/notifications/read": (body) => {
      const { ids, through, read } = body as { ids?: number[]; through?: number; read: boolean };
      for (const i of stories) if (through || ids?.includes(i.id)) i.read = read;
      return { status: 204 };
    },
    ...routes,
  });
}

test("the bell previews unread first, returns focus and marks through the cutoff without closing", async () => {
  const sent = signedIn();
  start("/notifications");
  const bell = await screen.findByRole("button", { name: "Notifications, 2 unread" });
  await userEvent.click(bell);
  let panel = within(screen.getByRole("dialog"));
  expect(document.activeElement).toBe(panel.getByRole("link", { name: /Story 1/ }));
  await userEvent.keyboard("{Escape}");
  expect(document.activeElement).toBe(bell);
  expect(sent.some((r) => r.route.startsWith("POST"))).toBe(false);
  await userEvent.click(bell);
  panel = within(screen.getByRole("dialog"));
  await userEvent.click(panel.getByText("Mark all as read"));
  await waitFor(() => expect(document.activeElement).toBe(panel.getByRole("link", { name: /Story 0/ })));
  expect(sent.find((r) => r.route.endsWith("/read"))?.body).toEqual({ through: 30, read: true });
});

test("new episodes are counted in their title alone, other titles beside the story", async () => {
  const story = (id: number, kind: string, title: string, body: string) => ({
    id,
    kind,
    title,
    body,
    count: 4,
    read: false,
    created_at: new Date().toISOString(),
    link: "/works/s1",
    subject: { type: "work", id: "s1" },
  });
  signedIn({
    "GET /api/v1/notifications": () => ({
      status: 200,
      body: {
        items: [
          story(1, "new_episodes", "4 new episodes of Harbor Lights", "Season 3, episodes 1 to 4"),
          story(2, "requests", "Your request is ready to watch", "Harbor Lights"),
        ],
        cutoff: 2,
        unread: 2,
      },
    }),
  });
  start("/notifications");
  const episodes = await screen.findByText("4 new episodes of Harbor Lights");
  expect(episodes.nextElementSibling?.textContent).toBe("Season 3, episodes 1 to 4");
  const request = screen.getByText("Your request is ready to watch");
  expect(request.nextElementSibling?.textContent).toBe("Harbor Lights · 4 updates");
});

test("Unread keeps the next action focused and opening a story follows its link", async () => {
  const sent = signedIn();
  start("/notifications/unread");
  await userEvent.click((await screen.findAllByRole("button", { name: /^Mark as read/ }))[0]!);
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: /^Mark as read/ })));
  await userEvent.click(screen.getByText("Story 2"));
  await waitFor(() => expect(at.current).toBe("/account/sessions"));
  expect(sent.filter((r) => r.route.endsWith("/read")).map((r) => r.body)).toEqual([
    { ids: [2], read: true },
    { ids: [3], read: true },
  ]);
});

test("locked Bosh alerts, the daily pause and personal channels share the saved preferences", async () => {
  const both = { bosh: true, push: true };
  const prefs = { kinds: { backup_failed: both, new_episodes: both }, summary_at: 540 };
  let saved: unknown = prefs;
  const sent = signedIn({
    "GET /api/v1/notifications/settings": () => ({ status: 200, body: saved }),
    "PUT /api/v1/notifications/settings": (body) => ({ status: 200, body: (saved = body) }),
  });
  start("/account/notifications");
  expect(((await screen.findByRole("checkbox", { name: "Failed backups, Bosh" })) as HTMLInputElement).disabled).toBe(
    true,
  );
  expect(screen.getByRole("link", { name: "Review sessions" }).getAttribute("href")).toBe("/account/sessions");
  await userEvent.click(screen.getByRole("checkbox", { name: /New episodes.*Push/ }));
  await userEvent.click(screen.getByRole("switch", { name: "Pause notifications every day" }));
  expect(await screen.findByLabelText("From")).toBeTruthy();
  expect(sent.filter((r) => r.route.startsWith("PUT")).at(-1)?.body).toEqual({
    ...prefs,
    kinds: { backup_failed: both, new_episodes: { bosh: true, push: false } },
    quiet: { from: 1320, until: 420 },
  });
});

test("a change keeps what another device saved meanwhile, and one kind's box never waits on another's", async () => {
  const both = { bosh: true, push: true };
  let saved: Record<string, unknown> = { kinds: { new_episodes: both, requests: both }, quiet: null, summary_at: 540 };
  signedIn({
    "GET /api/v1/notifications/settings": () => ({ status: 200, body: saved }),
    "PUT /api/v1/notifications/settings": (body) => ({ status: 200, body: (saved = body as typeof saved) }),
  });
  start("/account/notifications");
  const episodes = await screen.findByRole("checkbox", { name: /New episodes.*Push/ });
  saved = { ...saved, quiet: { from: 60, until: 120 } };
  await userEvent.click(episodes);
  await userEvent.click(screen.getByRole("checkbox", { name: "Requests, Push" }));
  const off = { bosh: true, push: false };
  await waitFor(() =>
    expect(saved).toEqual({
      kinds: { new_episodes: off, requests: off },
      quiet: { from: 60, until: 120 },
      summary_at: 540,
    }),
  );
});

test("a change that isn't saved is put back, and says so whatever is saved after it", async () => {
  const both = { bosh: true, push: true };
  let saved: Record<string, unknown> = { kinds: { new_episodes: both, requests: both }, quiet: null, summary_at: 540 };
  let refuse!: () => void;
  const refused = new Promise<void>((resolve) => (refuse = resolve));
  let puts = 0;
  signedIn({
    "GET /api/v1/notifications/settings": () => ({ status: 200, body: saved }),
    "PUT /api/v1/notifications/settings": async (body) => {
      if (puts++) return { status: 200, body: (saved = body as typeof saved) };
      await refused;
      return { status: 400, body: { code: "invalid", message: "Not saved" } };
    },
  });
  start("/account/notifications");
  const episodes = (await screen.findByRole("checkbox", { name: /New episodes.*Push/ })) as HTMLInputElement;
  const requests = screen.getByRole("checkbox", { name: "Requests, Push" }) as HTMLInputElement;
  await userEvent.click(episodes);
  await userEvent.click(requests);
  expect([episodes.checked, requests.checked]).toEqual([false, false]);
  refuse();
  await waitFor(() => expect(puts).toBe(2));
  await screen.findByText("Not saved");
  await waitFor(() => expect([episodes.checked, requests.checked]).toEqual([true, false]));
});

test("leaving a time as quiet hours go doesn't bring them back", async () => {
  let saved: Record<string, unknown> = { kinds: {}, quiet: { from: 1320, until: 420 }, summary_at: 540 };
  const sent = signedIn({
    "GET /api/v1/notifications/settings": () => ({ status: 200, body: saved }),
    "PUT /api/v1/notifications/settings": (body) => ({ status: 200, body: (saved = body as typeof saved) }),
  });
  const { client } = start("/account/notifications");
  const from = await screen.findByLabelText("From");
  fireEvent.change(from, { target: { value: "01:00" } });
  // Turned off on another device, as a refresh finds.
  client.setQueryData(["notice-settings"], { ...saved, quiet: null });
  await waitFor(() => expect(screen.queryByLabelText("From")).toBeNull());
  expect(client.isMutating()).toBe(0);
  expect(sent.some((r) => r.route.startsWith("PUT"))).toBe(false);
});

test("a time is saved once its field is left, not at each digit", async () => {
  const prefs = { kinds: {}, quiet: { from: 1320, until: 420 }, summary_at: 540 };
  const sent = signedIn({
    "GET /api/v1/notifications/settings": () => ({ status: 200, body: prefs }),
    "PUT /api/v1/notifications/settings": (body) => ({ status: 200, body }),
  });
  start("/account/notifications");
  const from = (await screen.findByLabelText("From")) as HTMLInputElement;
  from.focus();
  fireEvent.change(from, { target: { value: "01:00" } });
  fireEvent.change(from, { target: { value: "10:30" } });
  expect(document.activeElement).toBe(from);
  expect(from.disabled).toBe(false);
  expect(sent.some((r) => r.route.startsWith("PUT"))).toBe(false);
  await userEvent.tab();
  await waitFor(() =>
    expect(sent.filter((r) => r.route.startsWith("PUT")).map((r) => r.body)).toEqual([
      { ...prefs, quiet: { from: 630, until: 420 } },
    ]),
  );
});

test("all tasks expands the list independently of read state and the filter", async () => {
  const items: object[] = Array.from({ length: 4 }, (_, i) => ({
    id: String(i),
    name: "Source " + i,
    health: { state: "offline", reason: "cant_connect" },
  }));
  // Its reason was the server's DNS, which is back: not a task of its own.
  items.push({ id: "5", name: "Waiting", health: { state: "offline" } });
  signedIn({ "GET /api/v1/connections": () => ({ status: 200, body: { items } }) });
  start("/notifications");
  const bell = await screen.findByRole("button", { name: /Notifications, 2 unread, 4/ });
  await userEvent.click(bell);
  const panel = within(screen.getByRole("dialog"));
  expect(panel.queryByText("Source 3")).toBeNull();
  await userEvent.click(panel.getByRole("link", { name: "All 4 tasks" }));
  expect(await screen.findByText("Source 3")).toBeTruthy();
  await userEvent.click(screen.getByRole("link", { name: "Unread" }));
  await userEvent.click(await screen.findByText("Mark all as read"));
  expect(await screen.findByText("No unread notifications.")).toBeTruthy();
  expect(screen.getByText("Source 3")).toBeTruthy();
});

test("Radarr or Sonarr that's busy or failing is having trouble, not offline", async () => {
  const items = [
    { id: "r", name: "Radarr 4K", integration: "radarr", health: { state: "offline", reason: "fulfiller.failing" } },
    { id: "s", name: "Sonarr", integration: "sonarr", health: { state: "offline", reason: "fulfiller.failing" } },
    { id: "d", name: "Radarr", integration: "radarr", health: { state: "offline", reason: "cant_connect" } },
  ];
  signedIn({ "GET /api/v1/connections": () => ({ status: 200, body: { items } }) });
  start("/account/sessions");
  await userEvent.click(await screen.findByRole("button", { name: /Notifications, 2 unread, 3/ }));
  const panel = within(screen.getByRole("dialog"));
  expect(panel.getByRole("link", { name: /Radarr 4K is having trouble.*Requests for films wait/ })).toBeTruthy();
  expect(panel.getByRole("link", { name: /Sonarr is having trouble.*Requests for shows wait/ })).toBeTruthy();
  expect(panel.getAllByText("Connection offline")).toHaveLength(1);
  for (const link of panel.getAllByRole("link", { name: /trouble|offline/ }))
    expect(link.getAttribute("href")).toBe("/settings/automation");
});

test("a move signed in to for with an account that doesn't own its server asks for the one that does", async () => {
  const waiting = { state: "needs_sign_in", signed_in: false, report: false };
  let move: object = waiting;
  signedIn({ "GET /api/v1/moving-in/plex": () => ({ status: 200, body: move }) });
  const { client } = start("/account/sessions");
  await userEvent.click(await screen.findByRole("button", { name: /Notifications, 2 unread, 1/ }));
  expect(await screen.findByText("Sign in again to continue.")).toBeTruthy();
  move = { ...waiting, signed_in: true, wrong_account: true };
  await client.invalidateQueries({ queryKey: ["moving-in"], exact: true });
  expect(await screen.findByText("Sign in with the account that owns the server.")).toBeTruthy();
});

test("a late save cannot replace the next profile's notification choices", async () => {
  const prefs = { kinds: { requests: { bosh: true, push: true } }, summary_at: 540 };
  let finish!: () => void;
  const saving = new Promise<void>((resolve) => {
    finish = resolve;
  });
  const sent = signedIn({
    "GET /api/v1/notifications/settings": () => ({ status: 200, body: prefs }),
    "PUT /api/v1/notifications/settings": async (body) => {
      await saving;
      return { status: 200, body };
    },
  });
  const { client } = start("/account/notifications");
  await userEvent.click(await screen.findByRole("checkbox", { name: "Requests, Push" }));
  await waitFor(() => expect(sent.some((r) => r.route.startsWith("PUT"))).toBe(true));
  client.setQueryData(["me"], { ...me, profile: { ...me.profile, id: "other", main: false } });
  client.setQueryData(["notice-settings"], prefs);
  finish();
  await waitFor(() => expect(client.isMutating()).toBe(0));
  expect(client.getQueryData(["notice-settings"])).toEqual(prefs);
});

test("a notifier draft is private to its service and Escape returns to setup", async () => {
  const user = userEvent.setup();
  const sent = signedIn({
    "GET /api/v1/notifications/settings": () => ({
      status: 200,
      body: { kinds: { new_episodes: { bosh: true, push: true, ntfy: false } }, summary_at: 540 },
    }),
    "GET /api/v1/notifications/destinations": () => ({
      status: 200,
      body: [
        { service: "ntfy", revision: "one", origin: "https://topic.example.org", connected: false, paused: false },
      ],
    }),
    "POST /api/v1/notifications/destinations": () => ({ status: 204 }),
  });
  start("/account/notifications");
  const setup = await screen.findByRole("button", { name: "Set up ntfy" });
  await user.click(setup);
  expect(screen.getByText(/topic.example.org/)).toBeTruthy();
  await user.keyboard("{Escape}");
  await waitFor(() => expect(document.activeElement).toBe(setup));
  await user.click(setup);
  await user.type(screen.getByLabelText("Topic"), "films");
  await user.click(screen.getByRole("button", { name: "Save" }));
  await waitFor(() =>
    expect(sent.find((r) => r.route === "POST /api/v1/notifications/destinations")?.body).toEqual({
      service: "ntfy",
      revision: "one",
      action: "save",
      target: { destination: "films", token: null },
    }),
  );
});

test("a task stays through a refresh that fails, and goes when the server refuses it", async () => {
  let answer = {
    status: 200,
    body: { items: [{ id: "a", name: "Films", health: { state: "offline", reason: "cant_connect" } }] } as unknown,
  };
  const sent = signedIn({ "GET /api/v1/connections": () => answer });
  const { client } = start("/account/sessions");
  await screen.findByRole("button", { name: /Notifications, 2 unread, 1/ });
  const asked = () => sent.filter((r) => r.route === "GET /api/v1/connections").length;
  const again = async (status: number) => {
    const before = asked();
    answer = { status, body: { code: "failed", message: "No" } };
    await client.refetchQueries({ queryKey: ["settings", "connections"] });
    expect(asked()).toBeGreaterThan(before);
    expect(client.getQueryState(["settings", "connections"])?.status).toBe("error");
    await settled(client);
  };
  await again(500);
  expect(screen.getByRole("button", { name: /Notifications, 2 unread, 1/ })).toBeTruthy();
  await again(403);
  await screen.findByRole("button", { name: "Notifications, 2 unread" });
});

test("many tasks stay folded while the history is read, and under an empty filter", async () => {
  const items = [0, 1, 2, 3].map((i) => ({
    id: String(i),
    name: "Source " + i,
    health: { state: "offline", reason: "cant_connect" },
  }));
  let read!: () => void;
  const reading = new Promise<void>((resolve) => (read = resolve));
  const story = {
    id: 1,
    read: true,
    title: "Story",
    body: "",
    created_at: new Date().toISOString(),
    link: "/",
    count: 1,
  };
  signedIn({
    "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
    "GET /api/v1/notifications": async (_, url) => {
      await reading;
      const unread = url.searchParams.get("unread") === "true";
      return { status: 200, body: { items: unread ? [] : [story], next: null, unread: 0, cutoff: 1 } };
    },
  });
  start("/notifications/unread");
  const tasks = await screen.findByRole("button", { name: /\(4\)/ });
  expect(tasks.getAttribute("aria-expanded")).toBe("false");
  read();
  await screen.findByText("No unread notifications.");
  expect(tasks.getAttribute("aria-expanded")).toBe("false");
});
