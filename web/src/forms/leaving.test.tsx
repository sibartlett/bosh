// A form left while it saves (specs/web.md#administration): what was saved
// is saved, and listed, but nobody is brought back to it.
import { act, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, test } from "vitest";
import { closeForms, focused, held, ok, openForms, press, signedIn, type, type Answer } from "./testing";
import { at, settled, start, type Route } from "../testing";

beforeEach(openForms);
afterEach(closeForms);

const film = { id: "l2", name: "Films", kind: "movies", language: "en", country: "GB", locations: [] };
const smtp = {
  id: "mail",
  integration: "smtp",
  config: { host: "smtp.example.com", from: "library@example.com", port: 587, encryption: "STARTTLS" },
  secrets_set: [],
  health: { state: "online" },
};
const sd = { id: "c-sd", integration: "schedulesdirect", name: "Schedules Direct", config: {}, secrets_set: [] };
const provider = { id: "c-xt", integration: "m3u", name: "Northwind", channels: 12, groups: 2, choosing: false };

const mail = async () => {
  await type("SMTP server", "smtp.example.com");
  await type("From address", "library@example.com");
  await type("Username", "user");
  await type("Password", "pass");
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
  send: string;
  route: string;
  answer: Answer;
  /** What's read again; the mail server is put in its list as it's answered, tested below. */
  list?: string;
  after: string;
}[] = [
  {
    form: "mail server",
    path: "/settings/connections/smtp",
    fill: mail,
    send: "Test and save",
    route: "POST /api/v1/connections",
    answer: { status: 201, body: { connection: smtp, facts: [] } },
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
];

/** The connections, with the one a save adds once it's answered. */
function listedOnce(it: ReturnType<typeof held>, answer: Answer): Record<string, Route> {
  const { connection } = answer.body as { connection?: unknown };
  return {
    "GET /api/v1/connections": () => ({
      status: 200,
      body: { items: connection && it.answered() ? [connection] : [] },
    }),
  };
}

describe.each(saves)("left while it saves: $form", ({ path, fill, send, route, answer, list }) => {
  const saving = async () => {
    const it = held();
    const asked = signedIn({ [route]: it.route, ...listedOnce(it, answer) });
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

// Not the mail server: once saved, its page has no form.
test.each(saves.filter((s) => s.list))(
  "left and opened again, the first save leaves the new form alone: $form",
  async ({ path, fill, send, route, answer, after }) => {
    const it = held();
    signedIn({ [route]: it.route, "PATCH /api/v1/connections/c-sd": it.route, ...listedOnce(it, answer) });
    const { client } = start(path);
    await fill();
    await press(send);
    await it.sent();
    act(() => at.navigate("/settings/users"));
    await screen.findByRole("heading", { level: 1, name: "Users" });
    act(() => at.go(-1));
    await fill();
    const box = screen.getAllByRole<HTMLInputElement>("textbox").at(-1)!;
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
  const elsewhere = screen.getByRole("link", { name: "Skip to content" });
  act(() => elsewhere.focus());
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
