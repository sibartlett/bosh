// What every form does with an error (DESIGN.md#form-fields-and-errors):
// focus goes to the first field in error once it's drawn, so it's read with
// what's wrong, unless the person has gone on to something else.
import type { QueryClient } from "@tanstack/react-query";
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import {
  broken,
  closeForms,
  describedAs,
  focused,
  goElsewhere,
  held,
  ok,
  openForms,
  press,
  refused,
  signedIn,
  type,
  type Answer,
} from "./testing";
import { setTvMode, startTv, stopTv } from "../shell/tv";
import { settled, start, type Route } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

/** A connection that didn't open, as the server says it: of no field, with a reason. */
const because = (reason: string, reason_values = {}): Answer => ({
  status: 422,
  body: { code: "invalid", message: "The connection didn't open.", details: { reason, reason_values } },
});

/** Testing a Radarr that isn't added yet, and what one that answers says. */
const TEST_RADARR = "POST /api/v1/connections/fulfiller/test";
const radarrAnswered = {
  facts: [{ key: "fulfiller.found", values: { service: "Radarr", version: "5.14" } }],
  choices: { root_folders: [], quality_profiles: [] },
};

beforeEach(openForms);
afterEach(closeForms);

/** The reverse proxies' own form: its Add isn't the page's only one. */
const proxies = () => screen.getByLabelText("Add an address or network").closest("form")!;

/** The part of a page with this heading. */
const section = (name: string) => screen.getByRole("heading", { name }).closest("section")!;
const devices = () => section("Devices added by address");
const backups = {
  "GET /api/v1/server/backups": ok({
    folder: "/data/backups",
    folder_is_default: true,
    daily_at: "03:00",
    time_zone: "UTC",
    keep_daily: 7,
    keep_weekly: 4,
    next: "2026-12-26T03:00:00Z",
    last_good: null,
    passphrase: null,
    running: null,
    watching: 0,
    backups: [],
    failures: [],
  }),
};
const tv = {
  "GET /api/v1/live/providers": ok({
    items: [
      {
        id: "p1",
        integration: "m3u",
        name: "Northwind",
        in_use: [],
        own_limit: 1,
        refresh_hours: 24,
        channels: 12,
        groups: 2,
      },
    ],
  }),
  "GET /api/v1/live/settings": ok({
    days_ahead: 7,
    buffer_minutes: 5,
    jellyfin_channels: "all",
    recordings_folder: "/data/recordings",
    recordings_folder_set: false,
  }),
};
const fromFile = { on: true, source: "file", file_from_config: false, state: "waiting" };
const unread = { ...fromFile, file: "/data/bad.mmdb", state: "unreadable", file_problem: "notAList" };
const radarr = {
  id: "r1",
  integration: "radarr",
  name: "Radarr",
  config: { address: "http://radarr:7878" },
  secrets_set: ["api_key"],
};
const LIST = "The list’s file, on this server";

describe("a form's own check takes focus to the first field in error, read with what's wrong", () => {
  const expectFocus = async (control: () => HTMLElement, words: RegExp) => {
    await waitFor(() => expect(focused()).toBe(control()));
    expect(describedAs()).toMatch(words);
  };

  test("add a library", async () => {
    signedIn();
    start("/settings/libraries/new");
    await screen.findByLabelText("Name");
    await press("Add library");
    await expectFocus(() => screen.getByLabelText("Name"), /name/i);
    // The folders next, which only a button can stand for.
    await type("Name", "Films");
    await press("Add library");
    await expectFocus(() => screen.getByRole("button", { name: "Add a folder" }), /folder/i);
  });

  test("add a Live TV source, by Add and by Test", async () => {
    signedIn();
    start("/settings/live-tv/providers/new/xtream");
    await type("Server address", "http://line.example.tv:8080");
    await press("Test");
    await expectFocus(() => screen.getByLabelText("User name"), /Needed/);
    await type("User name", "sam");
    await press("Add");
    await expectFocus(() => screen.getByLabelText("Password"), /Needed/);
  });

  test("add a tuner, its address folded away", async () => {
    signedIn({
      "GET /api/v1/connections": ok({
        items: [{ id: "c", integration: "hdhomerun", config: { device_id: "10AA" }, secrets_set: [] }],
      }),
      "GET /api/v1/live/discover": ok({
        items: [{ device_id: "10AA", address: "http://192.168.1.40", tuners: 4 }],
      }),
    });
    start("/settings/live-tv/providers/new/hdhomerun");
    // Found, and added already: none is left to choose.
    await screen.findByText(/HDHomeRun 10AA/);
    const address = screen.getByLabelText("Tuner address");
    expect(address.closest("details")?.open).toBe(false);
    await press("Add the tuner");
    await expectFocus(() => address, /Needed/);
    expect(address.closest("details")?.open).toBe(true);
  });

  test("new invitation: which libraries, before a field below it", async () => {
    const sent = signedIn();
    start("/settings/users/invitations/new");
    await userEvent.click(await screen.findByRole("radio", { name: "Only these" }));
    await userEvent.click(screen.getByRole("checkbox", { name: "Movies" }));
    await press("Make the invitation");
    await expectFocus(() => screen.getByRole("radio", { name: "Only these" }), /librar/i);
    expect(sent.some((s) => s.route === "POST /api/v1/invitations")).toBe(false);
  });

  test("address setup", async () => {
    signedIn();
    start("/settings/network/address");
    await userEvent.click(await screen.findByRole("radio", { name: /A reverse proxy with a domain/ }));
    await type("Bosh’s address", "192.168.1.10");
    await press("Use this address");
    await expectFocus(() => screen.getByLabelText("Bosh’s address"), /An IP address has no certificate/);
  });

  test("Schedules Direct", async () => {
    signedIn();
    start("/settings/live-tv/guides/sd");
    await type("Password", "secret");
    await press("Sign in");
    await expectFocus(() => screen.getByLabelText("Schedules Direct user name"), /Needed/);
  });

  test("signing in to move in, and the server's address", async () => {
    let state: object = { signed_in: false };
    signedIn({
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: state }),
      "POST /api/v1/moving-in/plex/sign-in": () => {
        state = { signed_in: true, account: "sam@plex" };
        return { status: 200, body: state };
      },
    });
    start("/settings/moving-in");
    await userEvent.click(await screen.findByRole("link", { name: "Use a server address and token instead" }));
    await press("Connect");
    await expectFocus(() => screen.getByLabelText("Plex server address"), /Enter the Plex server's address/);
    await type("Plex server address", "192.168.1.20:32400");
    await press("Connect");
    await expectFocus(() => screen.getByLabelText("Plex token"), /token/i);
    await type("Plex token", "right");
    await press("Connect");
    await press("Continue with DS920");
    await expectFocus(() => screen.getByLabelText(/DS920.* address/), /Enter DS920/);
  });

  test("reverse proxies", async () => {
    signedIn();
    start("/settings/network");
    const field = await screen.findByLabelText("Add an address or network");
    await press("Add", proxies());
    await expectFocus(() => field, /Type an address or a network/);
  });

  test("TMDB's key", async () => {
    signedIn();
    start("/settings/connections");
    const field = await screen.findByLabelText("TMDB API key");
    await press("Save");
    await expectFocus(() => field, /Enter the key/);
  });

  test("a cast device", async () => {
    signedIn();
    start("/settings/network");
    const field = await screen.findByLabelText("IP address");
    await press("Add", devices());
    await expectFocus(() => field, /Enter the device's IP address/);
  });

  test("the backup folder", async () => {
    signedIn(backups);
    start("/settings/backups");
    const field = await screen.findByLabelText("Folder on the server");
    await userEvent.clear(field);
    await userEvent.type(field, "backups");
    await press("Save", section("Where"));
    await expectFocus(() => field, /Enter a full path/);
  });

  test("the places file", async () => {
    signedIn({ "GET /api/v1/network/places": ok(fromFile) });
    start("/settings/network");
    const field = await screen.findByLabelText(LIST);
    await press("Use this file");
    await expectFocus(() => field, /Enter the file’s path/);
  });
});

/** Each form filled in and sent, with the field the server refuses. */
const forms: {
  form: string;
  route: string;
  path: string;
  /** What else its page asks for. */
  has?: Record<string, Route>;
  fill: () => Promise<void>;
  send: string;
  /** Where Send is, when the page has another by its name. */
  within?: () => HTMLElement;
  field: string;
  /** The refusal, where it isn't by the field's name. */
  why?: Answer;
  control: () => HTMLElement;
}[] = [
  {
    form: "add a library",
    route: "POST /api/v1/libraries",
    path: "/settings/libraries/new",
    fill: async () => {
      await screen.findByLabelText("Country");
      await type("Name", "Films");
      await press("Add a folder");
      await press("Use this folder");
    },
    send: "Add library",
    field: "locations",
    control: () => screen.getByRole("button", { name: "Add a folder" }),
  },
  {
    form: "add a library, on Home",
    route: "POST /api/v1/libraries",
    path: "/",
    fill: async () => {
      await press("Add a library");
      await type("Name", "Films");
      await press("Choose folder…");
      await press("Use this folder");
    },
    send: "Add",
    field: "locations",
    control: () => screen.getByRole("button", { name: "Change…" }),
  },
  {
    form: "add a Live TV source",
    route: "POST /api/v1/live/providers",
    path: "/settings/live-tv/providers/new/m3u",
    fill: () => type("Playlist address", "http://line.example.tv/list.m3u"),
    send: "Add",
    field: "name",
    control: () => screen.getByLabelText("Name"),
  },
  {
    form: "new invitation",
    route: "POST /api/v1/invitations",
    path: "/settings/users/invitations/new",
    fill: () => type("Who it's for (optional)", "Grandma"),
    send: "Make the invitation",
    field: "age_limit",
    control: () => within(screen.getByRole("group", { name: "Age limit" })).getByRole("radio", { checked: true }),
  },
  {
    form: "new invitation's labels",
    route: "POST /api/v1/invitations",
    path: "/settings/users/invitations/new",
    fill: () => type("Who it's for (optional)", "Grandma"),
    send: "Make the invitation",
    field: "labels_hidden",
    control: () => screen.getByRole("button", { name: "Add labels" }),
  },
  {
    form: "automation",
    route: "POST /api/v1/connections",
    path: "/settings/automation/new/radarr",
    has: { [TEST_RADARR]: ok(radarrAnswered) },
    fill: async () => {
      await type("Address", "http://radarr:7878");
      await type("API key", "0123456789abcdef");
      await press("Test");
      await screen.findByText(/5\.14 answered/);
    },
    send: "Add Radarr",
    field: "name",
    control: () => screen.getByLabelText("Name"),
  },
  {
    form: "address setup",
    route: "PUT /api/v1/network/address",
    path: "/settings/network/address",
    fill: async () => {
      await userEvent.click(await screen.findByRole("radio", { name: /HTTPS at home only/ }));
      await type("Bosh’s address", "bosh.example.com");
    },
    send: "Use this address",
    field: "name",
    control: () => screen.getByLabelText("Bosh’s address"),
  },
  {
    form: "signing in to move in",
    route: "POST /api/v1/moving-in/plex/sign-in",
    path: "/settings/moving-in",
    fill: async () => {
      await userEvent.click(await screen.findByRole("link", { name: "Use a server address and token instead" }));
      await type("Plex server address", "192.168.1.20:32400");
      await type("Plex token", "wrong");
    },
    send: "Connect",
    field: "address",
    control: () => screen.getByLabelText("Plex server address"),
  },
  {
    form: "reverse proxies",
    route: "POST /api/v1/network/proxies",
    path: "/settings/network",
    fill: () => type("Add an address or network", "198.0.0.0/8"),
    send: "Add",
    within: proxies,
    field: "add",
    control: () => screen.getByLabelText("Add an address or network"),
  },
  {
    form: "TMDB's key",
    route: "POST /api/v1/connections",
    path: "/settings/connections",
    fill: () => type("TMDB API key", "0123456789abcdef"),
    send: "Save",
    field: "api_key",
    why: {
      status: 422,
      body: { code: "invalid", message: "That can't be used.", details: { reason: "tmdb.not_known_here" } },
    },
    control: () => screen.getByLabelText("TMDB API key"),
  },
  {
    form: "a cast device",
    route: "POST /api/v1/network/devices",
    path: "/settings/network",
    fill: () => type("IP address", "192.168.1.60"),
    send: "Add",
    within: devices,
    field: "address",
    control: () => screen.getByLabelText("IP address"),
  },
  {
    form: "the backup folder",
    route: "PATCH /api/v1/server/backups/settings",
    path: "/settings/backups",
    has: backups,
    fill: () => type("Folder on the server", "/more"),
    send: "Save",
    within: () => section("Where"),
    field: "folder",
    control: () => screen.getByLabelText("Folder on the server"),
  },
  {
    form: "the recordings folder",
    route: "PUT /api/v1/live/settings",
    path: "/settings/live-tv",
    has: tv,
    fill: () => type("Recordings folder", "/tv"),
    send: "Save",
    field: "recordings_folder",
    control: () => screen.getByLabelText("Recordings folder"),
  },
];

test.each(forms)("refused by the server: $form", async (row) => {
  const { route, path, has, fill, send, within: form, field, control } = row;
  const it = held();
  signedIn({ [route]: it.route, ...has });
  const { client } = start(path);
  await fill();
  /** Sent, with the answer still to come. */
  const sending = async () => {
    await press(send, form?.());
    await it.sent();
  };
  const answered = async (answer: Answer) => {
    await it.answer(answer);
    await settled(client);
  };
  const why = row.why ?? refused({ [field]: "That can't be used." });

  // Of no field: focus stays where it is.
  await sending();
  const before = focused();
  expect(before).not.toBe(control());
  await answered(broken);
  expect(screen.getByText("Something went wrong.")).toBeTruthy();
  expect(focused()).toBe(before);

  // Someone who has gone on to something else isn't taken back.
  await sending();
  const elsewhere = goElsewhere();
  await answered(why);
  expect(screen.getByText("That can't be used.")).toBeTruthy();
  expect(focused()).toBe(elsewhere);

  // Someone who waited goes to the field, read with why, as often as it's refused.
  for (let time = 0; time < 2; time++) {
    await sending();
    await answered(why);
    expect(focused()).toBe(control());
    expect(describedAs()).toMatch(/That can't be used\./);
    // Said once, beside its field.
    expect(screen.getAllByText("That can't be used.")).toHaveLength(1);
  }
});

test("a button that never had focus, as in Safari, leaves nobody to be moved on", async () => {
  const it = held();
  signedIn({ "POST /api/v1/network/proxies": it.route });
  const { client } = start("/settings/network");
  await type("Add an address or network", "198.0.0.0/8");
  const field = focused() as HTMLElement;
  act(() => field.blur());
  fireEvent.submit(proxies());
  await it.sent();
  // Where a dialog that closes with nothing to give focus back to puts it.
  act(() => screen.getByRole("main").focus());
  expect(focused()).toBe(screen.getByRole("main"));
  await it.answer(refused({ add: "That can't be used." }));
  await settled(client);
  expect(focused()).toBe(field);
});

test("a library's folder left out is where focus goes, not its name, refused before and forgotten now", async () => {
  // A frame drawn before anything else: what's on the page then is what counts.
  const it = held();
  signedIn({ "POST /api/v1/libraries": it.route });
  const { client } = start("/settings/libraries/new");
  await screen.findByLabelText("Country");
  await type("Name", "Films");
  await press("Add a folder");
  await press("Use this folder");
  await press("Add library");
  await it.answer(refused({ name: "That can't be used." }));
  await settled(client);
  await press(/^Leave out/);
  const frames = vi.spyOn(window, "requestAnimationFrame").mockImplementation((draw) => (draw(0), 0));
  onTestFinished(() => frames.mockRestore());
  await press("Add library");
  expect(focused()).toBe(screen.getByRole("button", { name: "Add a folder" }));
});

test("the form's own check forgets a refusal of a field put right since", async () => {
  const it = held();
  signedIn({ "POST /api/v1/live/providers": it.route });
  const { client } = start("/settings/live-tv/providers/new/m3u");
  await type("Name", "Northwind");
  await type("Playlist address", "http://line.example.tv/list.m3u");
  await press("Add");
  await it.answer(refused({ name: "That can't be used." }));
  await settled(client);
  await userEvent.clear(screen.getByLabelText("Playlist address"));
  await press("Add");
  await waitFor(() => expect(focused()).toBe(screen.getByLabelText("Playlist address")));
  expect(screen.queryByText("That can't be used.")).toBeNull();
  // Put right, it's forgotten at once.
  await type("Playlist address", "http://line.example.tv/list.m3u");
  await press("Add");
  await it.answer(refused({ name: "That can't be used." }));
  await settled(client);
  await type("Name", " 2");
  expect(screen.queryByText("That can't be used.")).toBeNull();
});

test("a name an automation service is refused for takes the place of what went wrong before", async () => {
  const it = held();
  signedIn({
    "GET /api/v1/connections": ok({ items: [radarr] }),
    "PATCH /api/v1/connections/r1": it.route,
  });
  const { client } = start("/settings/automation/r1");
  await screen.findByLabelText("Name");
  await press("Save");
  await it.answer(broken);
  await settled(client);
  expect(screen.getByText("Something went wrong.")).toBeTruthy();
  await press("Save");
  await it.answer(refused({ name: "That can't be used." }));
  await settled(client);
  expect(focused()).toBe(screen.getByLabelText("Name"));
  expect(screen.queryByText("Something went wrong.")).toBeNull();
});

test("a suggested proxy's refusal isn't the empty field's", async () => {
  const it = held();
  signedIn({ "POST /api/v1/network/proxies": it.route });
  const { client } = start("/settings/network");
  await screen.findByLabelText("Add an address or network");
  await press("Add", proxies());
  const field = screen.getByLabelText("Add an address or network");
  await waitFor(() => expect(focused()).toBe(field));
  await press("Trust 192.168.1.5");
  const trust = focused();
  await it.answer(refused({ add: "Not that one." }));
  await settled(client);
  expect(screen.getByText("Not that one.")).toBeTruthy();
  expect(focused()).toBe(trust);
});

test("on a TV, focus the page moved to a neighbor while it waited still goes to the field", async () => {
  startTv();
  setTvMode(true);
  // Only what's drawn is near.
  const drawn = vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 36, 36));
  onTestFinished(() => {
    drawn.mockRestore();
    setTvMode(false);
    stopTv();
  });
  const it = held();
  signedIn({ "POST /api/v1/libraries": it.route });
  const { client } = start("/settings/libraries/new");
  await screen.findByLabelText("Country");
  await type("Name", "Films");
  await press("Add a folder");
  await press("Use this folder");
  await press("Add library");
  const button = focused() as HTMLButtonElement;
  await it.sent();
  // As a browser takes focus from a button that can't be pressed: this one's blur() needs it to be.
  act(() => {
    button.disabled = false;
    button.blur();
    button.disabled = true;
  });
  expect(focused()).toBe(document.body);
  // The page gives it to one near.
  await waitFor(() => expect(focused()).not.toBe(document.body));
  expect(focused()).not.toBe(button);
  await it.answer(refused({ name: "There's one by that name." }));
  await settled(client);
  expect(focused()).toBe(screen.getByLabelText("Name"));
});

test("a places file that can't be read takes focus once it's asked for, not as the page opens or the list is read again", async () => {
  const it = held();
  let places: object = unread;
  signedIn({
    "PATCH /api/v1/network/places": it.route,
    "GET /api/v1/network/places": () => ({ status: 200, body: places }),
  });
  const { client } = start("/settings/network");
  const field = await screen.findByLabelText(LIST);
  await settled(client);
  // Said of the file as it was: nobody asked.
  expect(describedAs()).not.toMatch(/That file isn’t/);
  expect(field.getAttribute("aria-invalid")).toBe("true");
  expect(focused()).not.toBe(field);
  const use = async () => {
    await press("Use this file");
    await it.sent();
  };
  const answered = async () => {
    await it.answer({ status: 200, body: places });
    await settled(client);
  };
  // Someone who has gone on to something else isn't taken back.
  await use();
  const elsewhere = goElsewhere();
  await answered();
  expect(focused()).toBe(elsewhere);
  // Someone who waited goes to the field, as often as it can't be read.
  for (let time = 0; time < 2; time++) {
    await use();
    await answered();
    expect(focused()).toBe(field);
    expect(describedAs()).toMatch(/That file isn’t a country list/);
  }
  const button = screen.getByRole("button", { name: "Use this file" });
  act(() => button.focus());
  places = { ...unread };
  await act(() => client.invalidateQueries({ queryKey: ["settings", "network", "places"] }));
  await settled(client);
  expect(focused()).toBe(button);
});

test("choosing a file as the list, one already known not to be read, leaves focus on the choice", async () => {
  const it = held();
  signedIn({
    "PATCH /api/v1/network/places": it.route,
    "GET /api/v1/network/places": ok({ ...unread, source: "dbip", state: "waiting" }),
  });
  const { client } = start("/settings/network");
  await userEvent.click(await screen.findByRole("radio", { name: "A file on this server" }));
  const choice = focused();
  await it.answer({ status: 200, body: unread });
  await settled(client);
  expect(screen.getByLabelText(LIST).getAttribute("aria-invalid")).toBe("true");
  expect(focused()).toBe(choice);
});

test("the pause buffer's failure isn't the recordings folder's, refused before", async () => {
  const it = held();
  signedIn({ "PUT /api/v1/live/settings": it.route, ...tv });
  const { client } = start("/settings/live-tv");
  await type("Recordings folder", "/tv");
  await press("Save");
  await it.answer(refused({ recordings_folder: "That can't be used." }));
  await settled(client);
  const choice = screen.getByRole("radio", { name: /favorites/i });
  await userEvent.click(choice);
  await it.answer(broken);
  await settled(client);
  expect(focused()).toBe(choice);
});

describe("adding a tuner while Bosh looks for them", () => {
  const found = (...ids: string[]): Answer => ({
    status: 200,
    body: { items: ids.map((id) => ({ device_id: id, address: "http://192.168.1.40", tuners: 4 })) },
  });
  const looking = async () => {
    const it = held();
    const sent = signedIn({ "GET /api/v1/live/discover": it.route });
    const { client } = start("/settings/live-tv/providers/new/hdhomerun");
    const address = await screen.findByLabelText("Tuner address");
    const details = address.closest("details")!;
    expect(details.open).toBe(false);
    return { ...it, posted: () => sent.filter((s) => s.route.startsWith("POST")), client, address, details };
  };
  const tuner = () => screen.getByRole<HTMLInputElement>("radio", { name: /HDHomeRun 10AA/ });
  const later = (client: QueryClient) =>
    act(async () => void client.invalidateQueries({ queryKey: ["live", "discover"] }));
  /** None is found, and the page opens the address's part, which the browser tells of a moment later. */
  const noneFound = async ({ answer, client, details }: Awaited<ReturnType<typeof looking>>) => {
    await answer(found());
    await settled(client);
    await waitFor(() => expect(details.open).toBe(true));
    await act(() => new Promise((told) => setTimeout(told, 0)));
  };
  /** Opens the address's part by hand, or folds it. */
  const toggle = async (details: HTMLDetailsElement) => {
    const was = details.open;
    await userEvent.click(within(details).getByText("Not listed? Enter its address"));
    await waitFor(() => expect(details.open).toBe(!was));
  };

  test.each(["Add the tuner", "Test"])("%s asks for its address", async (button) => {
    const { address, details, posted } = await looking();
    await press(button);
    await waitFor(() => expect(focused()).toBe(address));
    expect(details.open).toBe(true);
    expect(describedAs()).toMatch(/Needed/);
    expect(posted()).toHaveLength(0);
  });

  test("one found since is the one chosen, and needs no address", async () => {
    const { address, answer, client } = await looking();
    await press("Add the tuner");
    await waitFor(() => expect(focused()).toBe(address));
    await answer(found("10AA"));
    await settled(client);
    expect(tuner().checked).toBe(true);
    expect(screen.queryByText("Needed.")).toBeNull();
    // Focus stays where it was put.
    expect(focused()).toBe(address);
  });

  test("an address being typed is kept as one is found", async () => {
    const { address, answer, client, posted } = await looking();
    await press("Add the tuner");
    await waitFor(() => expect(focused()).toBe(address));
    await type("Tuner address", "192.168.1.52");
    await answer(found("10AA"));
    await settled(client);
    expect(tuner().checked).toBe(false);
    await press("Add the tuner");
    await waitFor(() => expect(posted()).toHaveLength(1));
    expect(posted()[0]!.body).toMatchObject({ settings: { address: "192.168.1.52" } });
  });

  test("none found and the address folded away by hand, it's opened again to ask for it", async () => {
    const { address, answer, client, details } = await looking();
    await answer(found());
    await settled(client);
    await waitFor(() => expect(details.open).toBe(true));
    await toggle(details);
    await press("Add the tuner");
    await waitFor(() => expect(focused()).toBe(address));
    expect(details.open).toBe(true);
    expect(describedAs()).toMatch(/Needed/);
  });

  test("a tuner picked and then gone leaves the address open, as none is found", async () => {
    const { answer, client, details } = await looking();
    await answer(found("10AA", "10BB"));
    await settled(client);
    await toggle(details);
    await userEvent.click(screen.getByRole("radio", { name: /HDHomeRun 10BB/ }));
    await waitFor(() => expect(details.open).toBe(false));
    await later(client);
    await answer(found());
    await settled(client);
    await waitFor(() => expect(details.open).toBe(true));
  });

  test("with none picked, the first stays the one chosen though a later search lists another before it", async () => {
    const { answer, client, posted } = await looking();
    await answer(found("10AA", "10BB"));
    await settled(client);
    expect(tuner().checked).toBe(true);
    await later(client);
    await answer(found("10BB", "10AA"));
    await settled(client);
    expect(tuner().checked).toBe(true);
    await press("Add the tuner");
    await waitFor(() => expect(posted()).toHaveLength(1));
    expect(posted()[0]!.body).toMatchObject({ settings: { device_id: "10AA" } });
  });

  test("none found, then one by a later search, it's the one chosen, and nothing moves", async () => {
    const it = await looking();
    const { address, answer, client, details, posted } = it;
    await noneFound(it);
    act(() => address.focus());
    await later(client);
    await answer(found("10AA"));
    await settled(client);
    expect(tuner().checked).toBe(true);
    expect(details.open).toBe(true);
    expect(focused()).toBe(address);
    await press("Add the tuner");
    await waitFor(() => expect(posted()).toHaveLength(1));
    expect(posted()[0]!.body).toMatchObject({ settings: { device_id: "10AA" } });
  });

  test.each(["folded", "opened"])("the address %s by hand, one found by a later search isn't chosen", async (how) => {
    const it = await looking();
    const { answer, client, details } = it;
    await noneFound(it);
    await toggle(details);
    if (how === "opened") await toggle(details);
    await later(client);
    await answer(found("10AA"));
    await settled(client);
    expect(tuner().checked).toBe(false);
    expect(details.open).toBe(how === "opened");
  });

  test.each([
    ["Add the tuner", "POST /api/v1/live/providers"],
    ["Test", "POST /api/v1/live/providers/test"],
  ])("an address %s is refused for is shown and takes focus, though it was folded away", async (button, route) => {
    const it = held();
    signedIn({ [route]: it.route });
    const { client } = start("/settings/live-tv/providers/new/hdhomerun");
    await type("Tuner address", "192.168.1.52");
    const address = screen.getByLabelText("Tuner address");
    const details = address.closest("details")!;
    for (const reason of ["cant_connect", "hdhomerun.not_a_tuner"]) {
      await toggle(details);
      await press(button);
      await it.answer(because(reason));
      await settled(client);
      expect(details.open).toBe(true);
      expect(focused()).toBe(address);
      expect(address.getAttribute("aria-invalid")).toBe("true");
      expect(describedAs()).toMatch(/The connection didn't open\./);
      expect(screen.getAllByText("The connection didn't open.")).toHaveLength(1);
      // Put right, it isn't the one refused.
      await type("Tuner address", "0");
      expect(address.getAttribute("aria-invalid")).toBeNull();
      expect(screen.queryByText("The connection didn't open.")).toBeNull();
    }
    // Nor for a reason that isn't its address.
    await toggle(details);
    await press(button);
    await it.answer(because("dns_down"));
    await settled(client);
    expect(details.open).toBe(false);
    expect(address.getAttribute("aria-invalid")).toBeNull();
  });

  test("an address refused once a tuner is chosen instead leaves it chosen", async () => {
    const found10 = held();
    const it = held();
    signedIn({ "GET /api/v1/live/discover": found10.route, "POST /api/v1/live/providers": it.route });
    const { client } = start("/settings/live-tv/providers/new/hdhomerun");
    await found10.answer(found("10AA"));
    await type("Tuner address", "192.168.1.52");
    const details = screen.getByLabelText("Tuner address").closest("details")!;
    await waitFor(() => expect(details.open).toBe(true));
    await press("Add the tuner");
    await it.sent();
    await toggle(details);
    expect(tuner().checked).toBe(true);
    await it.answer(because("cant_connect"));
    await settled(client);
    expect(tuner().checked).toBe(true);
    expect(details.open).toBe(false);
    expect(screen.getByText("The connection didn't open.")).toBeTruthy();
    // It isn't about the tuner picked.
    await toggle(details);
    await userEvent.click(tuner());
    expect(screen.queryByText("The connection didn't open.")).toBeNull();
  });

  test("a tuner picked while an address is tested stays picked once it's refused", async () => {
    const search = held();
    const it = held();
    signedIn({ "GET /api/v1/live/discover": search.route, "POST /api/v1/live/providers/test": it.route });
    const { client } = start("/settings/live-tv/providers/new/hdhomerun");
    await search.answer(found("10AA"));
    await type("Tuner address", "192.168.1.52");
    await press("Test");
    await it.sent();
    await userEvent.click(tuner());
    await it.answer(because("cant_connect"));
    await settled(client);
    expect(tuner().checked).toBe(true);
    expect(screen.queryByText("The connection didn't open.")).toBeNull();
  });

  test("a tested address refused is marked, though Add failed for something else before", async () => {
    const it = held();
    signedIn({ "POST /api/v1/live/providers": () => broken, "POST /api/v1/live/providers/test": it.route });
    const { client } = start("/settings/live-tv/providers/new/hdhomerun");
    await type("Tuner address", "192.168.1.52");
    await press("Add the tuner");
    expect(await screen.findByText("Something went wrong.")).toBeTruthy();
    await press("Test");
    await it.answer(because("cant_connect"));
    await settled(client);
    expect(focused()).toBe(screen.getByLabelText("Tuner address"));
    expect(describedAs()).toMatch(/The connection didn't open\./);
    expect(screen.queryByText("Something went wrong.")).toBeNull();
  });

  test("Add pressed while Test asks: neither's refusal takes focus from who has gone on", async () => {
    const tests = held();
    const adds = held();
    signedIn({ "POST /api/v1/live/providers/test": tests.route, "POST /api/v1/live/providers": adds.route });
    const { client } = start("/settings/live-tv/providers/new/hdhomerun");
    await type("Tuner address", "192.168.1.52");
    await press("Test");
    await tests.sent();
    await press("Add the tuner");
    await adds.sent();
    const cancel = screen.getByRole("link", { name: "Cancel" });
    act(() => cancel.focus());
    await tests.answer(because("cant_connect"));
    await waitFor(() => expect(screen.getByLabelText("Tuner address").getAttribute("aria-invalid")).toBe("true"));
    expect(focused()).toBe(cancel);
    await adds.answer(because("cant_connect"));
    await settled(client);
    expect(focused()).toBe(cancel);
  });

  test("an address changed while it's asked isn't the one refused", async () => {
    const it = held();
    signedIn({ "POST /api/v1/live/providers": it.route });
    const { client } = start("/settings/live-tv/providers/new/hdhomerun");
    await type("Tuner address", "192.168.1.52");
    await press("Add the tuner");
    await it.sent();
    await type("Tuner address", "0");
    await it.answer(because("cant_connect"));
    await settled(client);
    expect(screen.getByLabelText("Tuner address").getAttribute("aria-invalid")).toBeNull();
  });

  test("none found leaves the address asked for", async () => {
    const { address, answer, client, details } = await looking();
    await press("Add the tuner");
    await waitFor(() => expect(focused()).toBe(address));
    await answer(found());
    await settled(client);
    expect(details.open).toBe(true);
    expect(screen.getByText("Needed.")).toBeTruthy();
    expect(focused()).toBe(address);
  });
});

describe("why an automation service didn't answer marks the field it's about", () => {
  const adding = async () => {
    const it = held();
    signedIn({ [TEST_RADARR]: it.route });
    const { client } = start("/settings/automation/new/radarr");
    await type("Address", "http://radarr:7878");
    await type("API key", "0123456789abcdef");
    const tested = async (answer: Answer) => {
      await press("Test");
      await it.answer(answer);
      await settled(client);
    };
    return { tested, sent: it.sent, answer: it.answer, client };
  };
  const invalid = () =>
    screen
      .getAllByRole("textbox")
      .concat(screen.getByLabelText("API key"))
      .filter((field) => field.getAttribute("aria-invalid") === "true");

  test.each([
    ["fulfiller.key_refused", "API key", /refused the key/],
    ["fulfiller.address_not_web", "Address", /isn’t a web address/],
    ["name_not_found", "Address", /couldn't find the address/],
    ["cant_connect", "Address", /Nothing answered at that address/],
    ["fulfiller.not_the_service", "Address", /not Radarr/],
    ["fulfiller.not_as_the_service", "Address", /not as Radarr would/],
  ])("%s", async (reason, label, words) => {
    const { tested } = await adding();
    // As often as it's tried.
    for (let time = 0; time < 2; time++) {
      await tested(because(reason, { found: "Sonarr" }));
      const field = screen.getByLabelText(label);
      expect(focused()).toBe(field);
      expect(invalid()).toEqual([field]);
      expect(describedAs()).toMatch(words);
      // Said once, where it was.
      expect(screen.getAllByText(words)).toHaveLength(1);
      expect(screen.getByText(words).closest("[role=status]")).toBeTruthy();
    }
  });

  test.each(["settings_invalid", "dns_down", "fulfiller.failing", "fulfiller.no_root_folders", "not_known_here"])(
    "%s, of neither alone, marks neither",
    async (reason) => {
      const { tested } = await adding();
      await tested(because(reason));
      expect(invalid()).toEqual([]);
      expect(focused()).toBe(screen.getByRole("button", { name: "Test" }));
    },
  );

  test("one that's busy or failing is said to have answered", async () => {
    const { tested } = await adding();
    await tested(because("fulfiller.failing"));
    expect(screen.getByText("Radarr answered, but it’s having trouble. Try again in a moment.")).toBeTruthy();
    expect(screen.queryByText(/Nothing answered/)).toBeNull();
  });

  test("someone who has gone on to something else isn't taken back, and the next Test forgets it", async () => {
    const { sent, answer, client } = await adding();
    await press("Test");
    await sent();
    const elsewhere = goElsewhere();
    await answer(because("fulfiller.key_refused"));
    await settled(client);
    expect(focused()).toBe(elsewhere);
    expect(invalid()).toEqual([screen.getByLabelText("API key")]);
    await press("Test");
    await sent();
    expect(invalid()).toEqual([]);
  });

  test.each([
    ["the address", "Address"],
    ["the key", "API key"],
  ])("%s changed since, neither is marked and nothing is said", async (_, label) => {
    const { tested } = await adding();
    await tested(because("fulfiller.key_refused"));
    expect(invalid()).toEqual([screen.getByLabelText("API key")]);
    await type(label, "1");
    expect(invalid()).toEqual([]);
    expect(screen.queryByText(/refused the key/)).toBeNull();
    expect(focused()).toBe(screen.getByLabelText(label));
  });

  test("a key put right while Test still asked isn't the one refused", async () => {
    const { sent, answer, client } = await adding();
    await press("Test");
    await sent();
    await type("API key", "right");
    await answer(because("fulfiller.key_refused"));
    await settled(client);
    expect(invalid()).toEqual([]);
    expect(screen.getByText(/refused the key/)).toBeTruthy();
    // Tested as it is now, it is.
    await press("Test");
    await answer(because("fulfiller.key_refused"));
    await settled(client);
    expect(invalid()).toEqual([screen.getByLabelText("API key")]);
  });

  test("what an earlier Test found isn't said again of an address changed since", async () => {
    const it = held();
    signedIn({ "GET /api/v1/connections": ok({ items: [radarr] }), "PATCH /api/v1/connections/r1": it.route });
    const { client } = start("/settings/automation/r1");
    await screen.findByLabelText("Address");
    await press("Test");
    const version = [{ key: "fulfiller.found", values: { service: "Radarr", version: "5.14" } }];
    await it.answer({ status: 200, body: { connection: radarr, facts: version } });
    await settled(client);
    expect(screen.getByText(/5\.14 answered/)).toBeTruthy();
    await type("Address", "1");
    expect(screen.queryByText(/answered/)).toBeNull();
    await press("Save");
    await it.answer(because("cant_connect"));
    await settled(client);
    expect(invalid()).toEqual([screen.getByLabelText("Address")]);
    await type("Address", "2");
    expect(screen.queryByText(/answered/)).toBeNull();
  });

  test.each([
    ["the key", "API key"],
    ["the address", "Address"],
  ])("%s typed while a Test that succeeds asks is kept, and isn't said to have answered", async (_, label) => {
    const it = held();
    signedIn({ [TEST_RADARR]: it.route });
    const { client } = start("/settings/automation/new/radarr");
    await type("Address", "http://radarr:7878");
    await type("API key", "0123456789abcdef");
    const answered = { status: 200, body: radarrAnswered };
    await press("Test");
    await it.sent();
    await type(label, "1");
    const typed = screen.getByLabelText<HTMLInputElement>(label).value;
    await it.answer(answered);
    await settled(client);
    expect(screen.getByLabelText<HTMLInputElement>(label).value).toBe(typed);
    expect(screen.queryByText(/answered/)).toBeNull();
    expect(screen.getByRole<HTMLButtonElement>("button", { name: "Add Radarr" }).disabled).toBe(true);
    // Tested as it is now, it is; and its key stays, for Add to send.
    await press("Test");
    await it.answer(answered);
    await settled(client);
    expect(screen.getByText(/5\.14 answered/)).toBeTruthy();
    expect(screen.getByLabelText<HTMLInputElement>("API key").value).toMatch(/^0123456789abcdef/);
  });

  test("a name changed while it's asked isn't the one refused", async () => {
    const it = held();
    signedIn({ "GET /api/v1/connections": ok({ items: [radarr] }), "PATCH /api/v1/connections/r1": it.route });
    const { client } = start("/settings/automation/r1");
    await screen.findByLabelText("Name");
    for (const button of ["Save", "Test"]) {
      await press(button);
      await it.sent();
      await type("Name", "s");
      const before = focused();
      await it.answer(refused({ name: "That can't be used." }));
      await settled(client);
      expect(invalid()).toEqual([]);
      expect(focused()).toBe(before);
      // Why it wasn't saved is still said, until it's changed again.
      expect(screen.getByText("That can't be used.")).toBeTruthy();
      await type("Name", "s");
      expect(screen.queryByText("That can't be used.")).toBeNull();
      // Sent as it is now, it is.
      await press(button);
      await it.answer(refused({ name: "That can't be used." }));
      await settled(client);
      expect(invalid()).toEqual([screen.getByLabelText("Name")]);
    }
  });

  test("one saved with a key it refuses, by Save", async () => {
    const it = held();
    signedIn({ "GET /api/v1/connections": ok({ items: [radarr] }), "PATCH /api/v1/connections/r1": it.route });
    const { client } = start("/settings/automation/r1");
    await type("API key", "wrong");
    await press("Save");
    await it.answer(because("fulfiller.key_refused"));
    await settled(client);
    expect(focused()).toBe(screen.getByLabelText("API key"));
    // Not said of what's being saved now.
    await press("Save");
    await it.sent();
    expect(invalid()).toEqual([]);
    expect(screen.queryByText(/refused the key/)).toBeNull();
    await it.answer(broken);
    await settled(client);
    expect(invalid()).toEqual([]);
  });
});

describe("TMDB's key, saved while TMDB can't be reached", () => {
  test.each([
    ["dns_down", /DNS isn't answering/],
    ["name_not_found", /couldn't find the address for TMDB/],
    ["cant_connect", /TMDB/],
  ])("%s is said below the form, and the key isn't marked", async (reason, words) => {
    const it = held();
    signedIn({ "POST /api/v1/connections": it.route });
    const { client } = start("/settings/connections");
    await type("TMDB API key", "0123456789abcdef");
    const key = screen.getByLabelText<HTMLInputElement>("TMDB API key");
    await press("Save", key.closest("form")!);
    const pressed = focused();
    await it.answer(because(reason));
    await settled(client);
    const said = screen.getByRole("alert");
    expect(said.textContent).toMatch(words);
    expect(key.compareDocumentPosition(said) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
    expect(key.getAttribute("aria-invalid")).toBeNull();
    expect(focused()).toBe(pressed);
    expect(key.value).toBe("0123456789abcdef");
  });
});
