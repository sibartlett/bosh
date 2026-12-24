// What every form does with an error (DESIGN.md#form-fields-and-errors):
// focus goes to the first field in error once it's drawn, so it's read with
// what's wrong, unless the person has gone on to something else.
import { act, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, onTestFinished, test, vi } from "vitest";
import {
  broken,
  closeForms,
  describedAs,
  focused,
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
import { settled, start } from "../testing";

beforeEach(openForms);
afterEach(closeForms);

/** The reverse proxies' own form: its Add isn't the page's only one. */
const proxies = () => screen.getByLabelText("Add an address or network").closest("form")!;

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
});

/** Each form filled in and sent, with the field the server refuses. */
const forms: {
  form: string;
  route: string;
  path: string;
  fill: () => Promise<void>;
  send: string;
  /** Where Send is, when the page has another by its name. */
  within?: () => HTMLElement;
  field: string;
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
    fill: async () => {
      await type("Address", "http://radarr:7878");
      await type("API key", "0123456789abcdef");
    },
    send: "Test",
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
];

test.each(forms)("refused by the server: $form", async ({ route, path, fill, send, within: form, field, control }) => {
  const it = held();
  signedIn({ [route]: it.route });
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
  const why = refused({ [field]: "That can't be used." });

  // Of no field: focus stays where it is.
  await sending();
  const before = focused();
  expect(before).not.toBe(control());
  await answered(broken);
  expect(screen.getByText("Something went wrong.")).toBeTruthy();
  expect(focused()).toBe(before);

  // Someone who has gone on to something else isn't taken back.
  await sending();
  const elsewhere = screen.getByRole("link", { name: "Skip to content" });
  act(() => elsewhere.focus());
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

test("a tuner found after Add was pressed is still the one chosen", async () => {
  const it = held();
  signedIn({ "GET /api/v1/live/discover": it.route });
  const { client } = start("/settings/live-tv/providers/new/hdhomerun");
  await screen.findByLabelText("Tuner address");
  await press("Add the tuner");
  await it.answer({
    status: 200,
    body: { items: [{ device_id: "10AA", address: "http://192.168.1.40", tuners: 4 }] },
  });
  await settled(client);
  expect(screen.getByRole<HTMLInputElement>("radio", { name: /HDHomeRun 10AA/ }).checked).toBe(true);
});

test("a name an automation service is refused for takes the place of what went wrong before", async () => {
  const it = held();
  const radarr = {
    id: "r1",
    integration: "radarr",
    name: "Radarr",
    config: { url: "http://radarr:7878" },
    secrets_set: ["api_key"],
  };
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
