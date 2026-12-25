import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, describe, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { forgetDoorShown } from "../signin/Door";
import { describedAs, focused, goElsewhere, held, press, refused, type } from "../forms/testing";
import { at, DROPPED, me, serve, settled, start, twoTabs, type Route } from "../testing";
import { choicesFor, chooseLibrary, forgetChoices, keepPlan, type Plan } from "./data";
import { forgetSignInPage } from "./SignIn";
import { minutes, move, progress, run } from "./testing";
import { libraryProblem, notFoundWhy, notKeptLines, personNotKept, pinOutcome, stepName } from "./words";

// Settings' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

const server = { id: "m1", name: "DS920", owned: true, reachable: true, version: "1.41.0" };

const attic = { ...server, id: "m2", name: "Attic" };

const library = (more: object = {}) => ({
  section: "1",
  title: "Movies",
  kind: "movies",
  items: 812,
  status: "already_here",
  into: "lib-movies",
  into_name: "Movies",
  folders: [{ plex_path: "/data/movies", path: "/media/movies", how: "known", checked: 40, sampled: 40 }],
  ...more,
});

const person = (more: object = {}) => ({
  plex_user: "u-robin",
  name: "Robin",
  kind: "member",
  becomes: "profile",
  can_be_account: true,
  found_again: false,
  protected: false,
  counts: { watched: 120, in_progress: 4, ratings: 9 },
  limits: { age: null, hidden: [], shown: [], not_kept: [], libraries: null },
  ...more,
});

const you = person({
  plex_user: "u-sam",
  name: "Sam",
  kind: "you",
  counts: { watched: 400, in_progress: 12, ratings: 30 },
});

function plan(more: object = {}) {
  return {
    ready: true,
    checks: { libraries: true, folders: true, people: true, watched: true },
    plan: {
      server,
      found: { watched: 520, in_progress: 16, ratings: 39 },
      friends: 2,
      libraries: [
        library(),
        library({
          section: "2",
          title: "Anime",
          kind: "shows",
          items: 40,
          status: "where_is_it",
          into: null,
          into_name: null,
          folders: [{ plex_path: "/data/anime", path: null, how: "not_found", checked: 0, sampled: 0 }],
        }),
        library({
          section: "3",
          title: "Photos",
          kind: "photos",
          items: 900,
          status: "stays_behind",
          into: null,
          into_name: null,
          folders: [],
        }),
      ],
      people: [
        you,
        person(),
        person({
          plex_user: "u-kid",
          name: "Kids",
          kind: "managed",
          protected: true,
          restriction: "little_kid",
          limits: { age: 5, hidden: [], shown: [], not_kept: [], libraries: null },
        }),
      ],
      ...more,
    },
  };
}

function signedIn(routes: Record<string, Route> = {}, who: object = me) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false, keys_needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Sam's server" } }),
    "GET /api/v1/libraries": () => ({
      status: 200,
      body: { items: [{ id: "lib-movies", name: "Movies", kind: "movies" }] },
    }),
    "GET /api/v1/moving-in/plex": () => ({ status: 200, body: move() }),
    "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: false } }),
    ...routes,
  });
}

const sentTo = (sent: { route: string; body: unknown }[], route: string) => sent.filter((s) => s.route === route);

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
  sessionStorage.clear();
  forgetDoorShown();
  forgetChoices();
  forgetSignInPage();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("with no move, the area says what comes over and what stays, and how to begin", async () => {
  signedIn();
  start("/settings/moving-in");
  expect(await screen.findByRole("heading", { name: "Move from Plex" })).toBeTruthy();
  expect(screen.getByRole("button", { name: "Sign in with Plex" })).toBeTruthy();
  expect(screen.getByRole("link", { name: "Use a server address and token instead" })).toBeTruthy();
  const lists = screen.getByRole("region", { name: "What comes over and what stays behind" });
  expect(within(lists).getByRole("heading", { name: "Comes over" })).toBeTruthy();
  expect(within(lists).getByText("Your files: they stay where they are")).toBeTruthy();
});

test("signing in with an address and a token, then choosing the server, opens the plan", async () => {
  let signed = false;
  const sent = signedIn({
    "GET /api/v1/moving-in/plex/sign-in": () => ({
      status: 200,
      body: signed ? { signed_in: true, account: "simon@plex" } : { signed_in: false },
    }),
    "POST /api/v1/moving-in/plex/sign-in": (body) => {
      if ((body as { token: string }).token !== "right")
        return { status: 400, body: { code: "plex_refused", message: "Plex refused the token." } };
      signed = true;
      return { status: 200, body: { signed_in: true, account: "simon@plex" } };
    },
    "GET /api/v1/moving-in/plex/servers": () => ({
      status: 200,
      body: [server, { id: "m2", name: "Nana's Plex", owned: false, reachable: true }],
    }),
    "POST /api/v1/moving-in/plex/server": () => ({ status: 200, body: server }),
    "GET /api/v1/moving-in/plex/plan": () => ({ status: 200, body: plan() }),
  });
  const user = userEvent.setup();
  start("/settings/moving-in");
  await user.click(await screen.findByRole("link", { name: "Use a server address and token instead" }));
  await user.click(await screen.findByRole("button", { name: "Connect" }));
  expect(await screen.findByText("Enter the Plex server's address.")).toBeTruthy();
  await user.type(screen.getByLabelText("Plex server address"), "192.168.1.20:32400");
  await user.type(screen.getByLabelText("Plex token"), "wrong");
  await user.click(screen.getByRole("button", { name: "Connect" }));
  expect(await screen.findByText(/Plex didn't accept that token/)).toBeTruthy();
  await user.clear(screen.getByLabelText("Plex token"));
  await user.type(screen.getByLabelText("Plex token"), "right");
  await user.click(screen.getByRole("button", { name: "Connect" }));
  // Only a server the account owns can come; a shared one says why not.
  expect(await screen.findByRole("radio", { name: /DS920/ })).toBeTruthy();
  expect(screen.getByText("Nana's Plex")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Continue with DS920" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Libraries on DS920" })).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/moving-in/plex/sign-in").at(-1)?.body).toEqual({
    token: "right",
    address: "192.168.1.20:32400",
  });
  expect(sentTo(sent, "POST /api/v1/moving-in/plex/server")[0]?.body).toEqual({ id: "m1" });
});

function choosing(routes: Record<string, Route> = {}) {
  sessionStorage.setItem(
    "bosh-moving-in",
    JSON.stringify({
      server: "m1",
      libraries: {},
      people: {},
      bring: { watch_history: true, collections_and_playlists: true, matches_and_edits: true, recording_rules: true },
    }),
  );
  return signedIn({
    "GET /api/v1/moving-in/plex/sign-in": () => ({
      status: 200,
      body: { signed_in: true, account: "simon@plex", server },
    }),
    "GET /api/v1/moving-in/plex/plan": () => ({ status: 200, body: plan() }),
    ...routes,
  });
}

const folderList = (path: string | null, names: string[]) => ({
  status: 200,
  body: {
    path,
    parent: path === null ? null : path.split("/").slice(0, -1).join("/") || null,
    more: false,
    items: names.map((name) => ({ name, path: `${path ?? ""}/${name}` })),
  },
});

test("libraries: each says where it goes, a missing folder is chosen on the server and checked", async () => {
  const sent = choosing({
    "GET /api/v1/folders": (_, url) => {
      const path = url.searchParams.get("path");
      if (path === null) return folderList(null, ["media"]);
      if (path === "/media") return folderList("/media", ["anime", "elsewhere"]);
      if (path === "/media/anime" || path === "/media/elsewhere") return folderList(path, []);
      return { status: 404, body: { code: "not_found", message: "That folder isn't there, or can't be read." } };
    },
    "POST /api/v1/moving-in/plex/folder": (body) =>
      (body as { path: string }).path === "/media/anime"
        ? { status: 200, body: { found: true, checked: 40, sampled: 40 } }
        : { status: 200, body: { found: false, checked: 0, sampled: 40, example: "Akira (1988)/Akira.mkv" } },
  });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/libraries");
  expect(await screen.findByRole("heading", { level: 1, name: "Libraries on DS920" })).toBeTruthy();
  expect(screen.getByText("Already here")).toBeTruthy();
  expect(screen.getByText("Where is it?")).toBeTruthy();
  expect(screen.getByText("Photo libraries stay behind: Bosh doesn't show photos.")).toBeTruthy();
  const ask = screen.getByRole("group", { name: "Where is /data/anime on this server?" });
  // Closed, with nothing said against it yet.
  expect(within(ask).getByText("No folder chosen")).toBeTruthy();
  expect(within(ask).queryByRole("alert")).toBeNull();
  expect(screen.queryByRole("textbox", { name: /Where is/ })).toBeNull();
  // /data isn't here, so it starts at the top.
  await user.click(within(ask).getByRole("button", { name: "Choose folder…" }));
  const picker = await screen.findByRole("region", { name: "Where is /data/anime on this server?" });
  await user.click(await within(picker).findByRole("button", { name: "media" }));
  await user.click(await within(picker).findByRole("button", { name: "elsewhere" }));
  await user.click(await within(picker).findByRole("button", { name: "Use this folder" }));
  expect(screen.queryByRole("region", { name: "Where is /data/anime on this server?" })).toBeNull();
  expect(within(ask).getByText("/media/elsewhere")).toBeTruthy();
  expect((await within(ask).findByRole("alert")).textContent).toMatch(/None of Plex's files are in \/media\/elsewhere/);
  await user.click(within(ask).getByRole("button", { name: "Change…" }));
  const again = await screen.findByRole("region", { name: "Where is /data/anime on this server?" });
  // It opens again beside the folder chosen.
  await user.click(await within(again).findByRole("button", { name: "anime" }));
  await user.click(await within(again).findByRole("button", { name: "Use this folder" }));
  await waitFor(() => expect(sentTo(sent, "POST /api/v1/moving-in/plex/folder")).toHaveLength(2));
  expect(sentTo(sent, "POST /api/v1/moving-in/plex/folder")[1]?.body).toEqual({
    plex_path: "/data/anime",
    path: "/media/anime",
  });
});

test("a missing folder's picker starts at the deepest parent that's here, and closing it unchosen asks again", async () => {
  choosing({
    "GET /api/v1/folders": (_, url) => {
      const path = url.searchParams.get("path");
      if (path === "/data") return folderList("/data", ["films", "series"]);
      if (path === null) return folderList(null, ["data"]);
      return { status: 404, body: { code: "not_found", message: "That folder isn't there, or can't be read." } };
    },
  });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/libraries");
  const ask = await screen.findByRole("group", { name: "Where is /data/anime on this server?" });
  const open = within(ask).getByRole("button", { name: "Choose folder…" });
  await user.click(open);
  const picker = await screen.findByRole("region", { name: "Where is /data/anime on this server?" });
  expect(await within(picker).findByRole("button", { name: "series" })).toBeTruthy();
  // Focus is on the picker once its start is found, so Esc reaches it.
  expect(document.activeElement).toBe(picker);
  expect(within(picker).getByText("/data")).toBeTruthy();
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("region", { name: "Where is /data/anime on this server?" })).toBeNull();
  expect(document.activeElement).toBe(open);
  expect(within(ask).getByRole("alert").textContent).toBe("Choose where its folder is, or turn Bring off.");
});

test("the password asked for while the picker finds its start, and cancelled, isn't asked again", async () => {
  const sent = choosing({
    "GET /api/v1/folders": () => ({
      status: 403,
      body: { code: "confirmation_required", message: "Confirm it's you." },
    }),
  });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/libraries");
  const ask = await screen.findByRole("group", { name: "Where is /data/anime on this server?" });
  await user.click(within(ask).getByRole("button", { name: "Choose folder…" }));
  const prompt = await screen.findByRole("dialog", { name: "Confirm it's you" });
  await user.click(within(prompt).getByRole("button", { name: "Cancel" }));
  const picker = await screen.findByRole("region", { name: "Where is /data/anime on this server?" });
  // Said, with Try again: not one folder up, nor the top, asked about again.
  expect(await within(picker).findByRole("button", { name: "Try again" })).toBeTruthy();
  expect(screen.queryByRole("dialog", { name: "Confirm it's you" })).toBeNull();
  expect(sentTo(sent, "GET /api/v1/folders")).toHaveLength(1);
});

test("Continue doesn't go on while a library is brought without its folder", async () => {
  choosing({ "GET /api/v1/folders": () => folderList(null, ["media"]) });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/libraries");
  const ask = await screen.findByRole("group", { name: "Where is /data/anime on this server?" });
  expect(within(ask).queryByRole("alert")).toBeNull();
  expect(screen.queryByText(/still needs/)).toBeNull();
  await user.click(screen.getByRole("link", { name: "Continue" }));
  expect(screen.getByRole("heading", { level: 1, name: "Libraries on DS920" })).toBeTruthy();
  expect(within(ask).getByRole("alert").textContent).toBe("Choose where its folder is, or turn Bring off.");
  expect(document.activeElement).toBe(within(ask).getByRole("button", { name: "Choose folder…" }));
  expect(screen.getByText("1 library still needs its folder.").getAttribute("role")).toBe("status");
});

test("Continue goes on once the missing folder is found", async () => {
  let found = false;
  choosing({
    "GET /api/v1/folders": (_, url) => {
      const path = url.searchParams.get("path");
      if (path === null) return folderList(null, ["media"]);
      if (path === "/media") return folderList("/media", ["anime"]);
      if (path === "/media/anime") return folderList(path, []);
      return { status: 404, body: { code: "not_found", message: "That folder isn't there, or can't be read." } };
    },
    "POST /api/v1/moving-in/plex/folder": () => {
      found = true;
      return { status: 200, body: { found: true, checked: 40, sampled: 40 } };
    },
    "GET /api/v1/moving-in/plex/plan": () => {
      const body = plan();
      if (found) {
        body.plan.libraries[1] = library({
          section: "2",
          title: "Anime",
          kind: "shows",
          items: 40,
          status: "new",
          into: null,
          into_name: null,
          folders: [{ plex_path: "/data/anime", path: "/media/anime", how: "known", checked: 40, sampled: 40 }],
        });
      }
      return { status: 200, body };
    },
  });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/libraries");
  const ask = await screen.findByRole("group", { name: "Where is /data/anime on this server?" });
  await user.click(screen.getByRole("link", { name: "Continue" }));
  expect(within(ask).getByRole("alert")).toBeTruthy();
  await user.click(within(ask).getByRole("button", { name: "Choose folder…" }));
  await user.click(await screen.findByRole("button", { name: "media" }));
  await user.click(await screen.findByRole("button", { name: "anime" }));
  await user.click(await screen.findByRole("button", { name: "Use this folder" }));
  await waitFor(() => expect(screen.queryByRole("group", { name: "Where is /data/anime on this server?" })).toBeNull());
  await waitFor(() => expect(document.activeElement).toBe(screen.getByText("/media/anime").closest("li")));
  expect(screen.queryByText(/still needs/)).toBeNull();
  await user.click(screen.getByRole("link", { name: "Continue" }));
  expect(await screen.findByRole("heading", { level: 1, name: "People on DS920" })).toBeTruthy();
});

test("Continue goes on once the library without its folder isn't brought", async () => {
  choosing();
  const user = userEvent.setup();
  start("/settings/moving-in/plan/libraries");
  await screen.findByRole("group", { name: "Where is /data/anime on this server?" });
  await user.click(screen.getByRole("link", { name: "Continue" }));
  expect(screen.getByText("1 library still needs its folder.").getAttribute("role")).toBe("status");
  await user.click(screen.getByRole("switch", { name: "Bring Anime" }));
  expect(screen.queryByText(/still needs/)).toBeNull();
  await user.click(screen.getByRole("link", { name: "Continue" }));
  expect(await screen.findByRole("heading", { level: 1, name: "People on DS920" })).toBeTruthy();
});

test("people: your own PIN isn't offered when your Plex profile has none", async () => {
  choosing();
  start("/settings/moving-in/plan/people");
  expect(await screen.findByRole("heading", { level: 1, name: "People on DS920" })).toBeTruthy();
  expect(screen.getByText(/Your Plex history comes to your profile/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Type your PIN" })).toBeNull();
  expect(screen.queryByLabelText("Your profile's PIN (optional)")).toBeNull();
});

test("people: your own PIN is offered when your Plex profile has one", async () => {
  choosing({
    "GET /api/v1/moving-in/plex/plan": () => {
      const body = plan();
      body.plan.people[0] = { ...you, protected: true };
      return { status: 200, body };
    },
  });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/people");
  await user.click(await screen.findByRole("button", { name: "Type your PIN" }));
  const field = screen.getByLabelText("Your profile's PIN (optional)");
  expect(document.activeElement).toBe(field);
  await user.type(field, "1");
  expect(screen.queryByText("A PIN is 4 to 6 digits.")).toBeNull();
  await user.tab();
  expect(screen.getByText("A PIN is 4 to 6 digits.")).toBeTruthy();
  // Come back to, it still says so.
  cleanup();
  start("/settings/moving-in/plan/people");
  expect(await screen.findByText("A PIN is 4 to 6 digits.")).toBeTruthy();
});

test("not kept: Plex limits matched only nearly are one line, however many; other reasons keep their own", () => {
  expect(notKeptLines(["content_rating_filter", "rating_gap", "unrated_hidden"])).toEqual(["other"]);
  // Limits that couldn't be set at all aren't a near match: their own line.
  expect(notKeptLines(["rating_gap", "limits"])).toEqual(["other", "limits"]);
  expect(personNotKept("limits", "Violet")).toBe("Violet's limits couldn't be set. Set them in Users.");
  expect(notKeptLines(["rating_gap", "libraries_closed", "filters_by_type", "history_unread"])).toEqual([
    "other",
    "libraries_closed",
    "history_unread",
  ]);
  expect(notKeptLines(["only_libraries_brought"])).toEqual(["only_libraries_brought"]);
  expect(notKeptLines(undefined)).toEqual([]);
});

function limitsNotKept(notKept: string[], sections: string[] | null = null) {
  return choosing({
    "GET /api/v1/moving-in/plex/plan": () => {
      const body = plan();
      body.plan.people[1] = person({
        limits: { age: sections ? null : 13, hidden: [], shown: [], not_kept: notKept, sections },
      });
      return { status: 200, body };
    },
  });
}

const LIMITS_LINE = "Some Plex limits don't carry over exactly. Check them after moving in.";

test("people: several Plex limits not kept exactly say so in one line", async () => {
  limitsNotKept(["content_rating_filter", "filters_by_type", "rating_gap", "unrated_hidden", "picture_unread"]);
  start("/settings/moving-in/plan/people");
  const limits = await screen.findByRole("list", { name: "Robin's limits from Plex" });
  expect(within(limits).getAllByText(LIMITS_LINE)).toHaveLength(1);
  // The age, the libraries it opens, and the one line: a picture's reason is the report's to say.
  expect(within(limits).getAllByRole("listitem")).toHaveLength(3);
});

test("people: a flag that starts a name stands whole in its circle", async () => {
  // As code points, as no emoji goes in the client's files (AGENTS.md).
  const france = "\u{1F1EB}\u{1F1F7}";
  const name = france + " Amélie";
  choosing({
    "GET /api/v1/moving-in/plex/plan": () => {
      const body = plan();
      body.plan.people[1] = person({ name });
      return { status: 200, body };
    },
  });
  start("/settings/moving-in/plan/people");
  const card = (await screen.findByRole("heading", { level: 3, name })).closest("li")!;
  expect(card.querySelector("[aria-hidden]")?.textContent).toBe(france);
});

test("people: labels show alone, or as well as what the age allows", async () => {
  choosing({
    "GET /api/v1/moving-in/plex/plan": () => {
      const body = plan();
      body.plan.people[1] = person({
        limits: { age: 8, hidden: [], shown: ["Override: Kids"], show: "as_well", not_kept: [], sections: null },
      });
      body.plan.people[2] = person({
        plex_user: "u-kid",
        name: "Kids",
        kind: "managed",
        limits: { age: 8, hidden: [], shown: ["Cartoons"], show: "instead", not_kept: [], sections: null },
      });
      // With no age, labels shown as well change nothing.
      body.plan.people.push(
        person({
          plex_user: "u-idle",
          name: "Idle",
          limits: { age: null, hidden: [], shown: ["Kids"], show: "as_well", not_kept: [], sections: null },
        }),
      );
      return { status: 200, body };
    },
  });
  start("/settings/moving-in/plan/people");
  const robin = await screen.findByRole("list", { name: "Robin's limits from Plex" });
  expect(within(robin).getByText("Also Override: Kids, even above the age")).toBeTruthy();
  expect(within(robin).queryByText(/^Only/)).toBeNull();
  const kids = screen.getByRole("list", { name: "Kids' limits from Plex" });
  expect(within(kids).queryByText(/8/)).toBeNull();
  expect(within(kids).getByText("Only Cartoons")).toBeTruthy();
  const idle = screen.getByRole("list", { name: "Idle's limits from Plex" });
  expect(
    within(idle)
      .getAllByRole("listitem")
      .map((item) => item.textContent),
  ).toEqual(["No limits"]);
});

test("people: limits Plex wouldn't say keep their own line", async () => {
  limitsNotKept(["plex_limits_unread"], []);
  start("/settings/moving-in/plan/people");
  const limits = await screen.findByRole("list", { name: "Robin's limits from Plex" });
  expect(within(limits).getByText("Opens no libraries")).toBeTruthy();
  expect(within(limits).getByText("Plex wouldn't say what their limits are; set them after moving in.")).toBeTruthy();
  expect(within(limits).queryByText(LIMITS_LINE)).toBeNull();
});

test("people: a protected one's PIN is checked with Plex before it counts", async () => {
  const sent = choosing({
    "POST /api/v1/moving-in/plex/pin": (body) =>
      (body as { pin: string }).pin === "1234"
        ? { status: 204 }
        : {
            status: 400,
            body: {
              code: "invalid",
              message: "That isn't Kids' PIN.",
              details: { fields: { pin: "Plex says that isn't Kids' PIN." } },
            },
          },
  });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/people");
  expect(await screen.findByRole("heading", { level: 1, name: "People on DS920" })).toBeTruthy();
  expect(screen.getByText("Needs a PIN")).toBeTruthy();
  const pin = screen.getByLabelText("Kids' Plex PIN");
  await user.type(pin, "12");
  await user.click(screen.getByRole("button", { name: "Check with Plex" }));
  expect(await screen.findByText("Type Plex's PIN: 4 digits.")).toBeTruthy();
  await user.clear(pin);
  await user.type(pin, "9999");
  await user.click(screen.getByRole("button", { name: "Check with Plex" }));
  expect(await screen.findByText(/Plex says that isn't Kids' PIN/)).toBeTruthy();
  await user.clear(screen.getByLabelText("Kids' Plex PIN"));
  await user.type(screen.getByLabelText("Kids' Plex PIN"), "1234");
  await user.click(screen.getByRole("button", { name: "Check with Plex" }));
  expect(await screen.findByText("Kids' PIN is right. It becomes their profile's PIN here.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/moving-in/plex/pin").at(-1)?.body).toEqual({ plex_user: "u-kid", pin: "1234" });
});

test("review opens the missing folder or PIN directly and updates after a verified PIN", async () => {
  choosing({ "POST /api/v1/moving-in/plex/pin": () => ({ status: 200, body: {} }) });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/check");
  await user.click(await screen.findByRole("button", { name: /Choose folder/ }));
  expect(screen.getByRole("group", { name: /Where is .*anime/ })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Back to review" }));
  await user.click(screen.getByRole("button", { name: /Enter PIN/ }));
  const field = screen.getByLabelText("Kids' Plex PIN");
  expect(document.activeElement === field).toBe(true);
  await user.type(field, "1234");
  await user.click(screen.getByRole("button", { name: "Check with Plex" }));
  expect(await screen.findByRole("button", { name: "Move in now" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Enter PIN/ })).toBeNull();
  await waitFor(() =>
    expect(document.activeElement === screen.getByRole("button", { name: /Choose folder/ })).toBe(true),
  );
  expect(screen.getByText(/Choose each missing folder/)).toBeTruthy();
});

test("check and move in: the request carries the choices, then the move's progress shows", async () => {
  let started = false;
  const sent = choosing({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: started
        ? move({ state: "running", signed_in: true, run: run({ step: "backup" }) })
        : move({ signed_in: true }),
    }),
    "POST /api/v1/moving-in/plex/start": () => {
      started = true;
      return { status: 200, body: run({ step: "backup" }) };
    },
  });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/check");
  expect(await screen.findByRole("heading", { level: 1, name: "Check and move in" })).toBeTruthy();
  expect(screen.getByText("What Bosh will bring from DS920.")).toBeTruthy();
  const comesOver = screen.getByRole("heading", { name: "Comes over" }).parentElement!;
  // The libraries and people coming, by name.
  expect(within(comesOver).getByText("Movies")).toBeTruthy();
  expect(within(comesOver).getByText("Sam, Robin, and Kids")).toBeTruthy();
  expect(screen.getByText("A backup comes first").tagName).toBe("STRONG");
  expect(screen.getByText(/, so the move can be undone\./)).toBeTruthy();
  expect(screen.getByText("The move can take a while. You can leave this page; it carries on.")).toBeTruthy();
  const attention = screen.getByRole("region", { name: "Needs your attention" });
  expect(within(attention).getByText("Bosh can't find a folder for Anime.")).toBeTruthy();
  expect(within(attention).getByText("History for Kids needs a PIN.")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Move in now" }));
  expect(sentTo(sent, "POST /api/v1/moving-in/plex/start")).toHaveLength(0);
  chooseLibrary("2", { bring: false }, { bring: true });
  await waitFor(() => expect(screen.queryByText(/Choose each missing folder/)).toBeNull());
  await user.click(screen.getByRole("button", { name: "Move in now" }));
  expect(await screen.findByRole("heading", { name: "Moving in" })).toBeTruthy();
  const body = sentTo(sent, "POST /api/v1/moving-in/plex/start")[0]?.body as {
    again: boolean;
    libraries: { section: string; bring: boolean }[];
    people: { plex_user: string; becomes: string }[];
  };
  expect(body.again).toBe(false);
  expect(body.libraries.map((l) => [l.section, l.bring])).toEqual([
    ["1", true],
    ["2", false],
  ]);
  expect(body.people.map((p) => p.becomes)).toEqual(["profile", "profile", "profile"]);
});

test("a move under way shows its steps; Stop asks first, and what came stays", async () => {
  let stopped = false;
  const sent = signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: stopped
        ? move({
            state: "stopped",
            signed_in: true,
            run: run({ why: "stopped", ended: minutes(20) }),
            undo: { backup: "b1", kind: "before_moving_in", run_kind: "first", started: minutes(0) },
          })
        : move({ state: "running", signed_in: true, run: run() }),
    }),
    "DELETE /api/v1/moving-in/plex": () => {
      stopped = true;
      return { status: 204 };
    },
  });
  const user = userEvent.setup();
  start("/settings/moving-in");
  expect(await screen.findByText("3 of 13 steps done")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Stop" }));
  const dialog = await screen.findByRole("dialog", { name: "Stop moving in?" });
  await user.click(within(dialog).getByRole("button", { name: "Stop" }));
  expect(await screen.findByRole("heading", { name: "Moving in stopped" })).toBeTruthy();
  expect(sentTo(sent, "DELETE /api/v1/moving-in/plex")).toHaveLength(1);
  expect(screen.getByRole("button", { name: "Undo moving in…" })).toBeTruthy();
});

test("after a restart, a move waits for Plex's sign-in, and says so", async () => {
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({ status: 200, body: move({ state: "needs_sign_in", run: run() }) }),
  });
  start("/settings/moving-in");
  expect(await screen.findByText("Sign in with Plex to carry on")).toBeTruthy();
  expect(screen.getByText(/Your Plex sign-in ended\. Sign in again/)).toBeTruthy();
});

describe("signed in to a Plex account that doesn't own the move's server", () => {
  const MOVE = "GET /api/v1/moving-in/plex";
  const SIGN_IN = "GET /api/v1/moving-in/plex/sign-in";
  const RESUMED = "Signed in with Plex. The move carries on.";
  const NOT_THEIRS = "This Plex account doesn't own DS920";
  const ANOTHER = { name: "Sign in with another Plex account" };
  const ended = (state: string, more: object = {}) =>
    move({ state, signed_in: true, run: run({ ended: minutes(40) }), ...more });

  /** Signs in by the token's form for a move, which `now` says of. */
  const signInFor = async (
    after: string,
    before: object,
    now: object,
    more: Record<string, Route> = {},
    answer: object = { signed_in: true },
  ) => {
    const it = held();
    let shown = before;
    const sent = signedIn({
      [MOVE]: () => ({ status: 200, body: shown }),
      [SIGN_IN]: () => ({ status: 200, body: { signed_in: shown !== before } }),
      "POST /api/v1/moving-in/plex/sign-in": it.route,
      ...more,
    });
    const { client } = start("/settings/moving-in");
    // What the move was before the sign-in is known.
    await screen.findByRole("heading", { level: 1, name: /Moving in/ });
    act(() => at.navigate("/settings/moving-in/connect/token", { state: { after } }));
    await type("Plex server address", "192.168.1.20:32400");
    await type("Plex token", "token");
    await press("Connect");
    shown = now;
    await it.answer({ status: 200, body: answer });
    await settled(client);
    return { sent, client, tell: (state: object) => (shown = state) };
  };

  test("a waiting move doesn't say it carries on, and asks for another account", async () => {
    const { client, tell } = await signInFor(
      "resume",
      move({ state: "needs_sign_in", run: run() }),
      move({ state: "needs_sign_in", signed_in: true, wrong_account: true, run: run() }),
      {},
      { signed_in: true, wrong_account: true },
    );
    expect(at.current).toBe("/settings/moving-in");
    expect(screen.getByText(NOT_THEIRS)).toBeTruthy();
    expect(screen.getByRole("button", ANOTHER)).toBeTruthy();
    expect(screen.queryByText(RESUMED)).toBeNull();
    expect(screen.queryByText("Sign in with Plex to carry on")).toBeNull();
    // Its owner signed in elsewhere.
    tell(move({ state: "running", signed_in: true, run: run() }));
    await act(() => client.invalidateQueries({ queryKey: ["moving-in"], exact: true }));
    await waitFor(() => expect(screen.queryByRole("button", ANOTHER)).toBeNull());
    expect(screen.getByText(/The move carries on with the sign-in it already has\.$/)).toBeTruthy();
  });

  test("one the owner signed in for meanwhile says why it wasn't taken, and doesn't ask again", async () => {
    const { client, tell } = await signInFor(
      "resume",
      move({ state: "needs_sign_in", run: run() }),
      move({ state: "running", signed_in: true, run: run() }),
      {},
      { signed_in: true, wrong_account: true },
    );
    expect(at.current).toBe("/settings/moving-in");
    expect(screen.getByText(NOT_THEIRS)).toBeTruthy();
    expect(
      screen.getByText(
        /^Only the account that owns a server can .* The move carries on with the sign-in it already has\.$/,
      ),
    ).toBeTruthy();
    expect(screen.queryByText(RESUMED)).toBeNull();
    expect(screen.queryByRole("button", ANOTHER)).toBeNull();
    // Plex refuses the owner's: another is asked for, once.
    tell(move({ state: "needs_sign_in", signed_in: true, run: run() }));
    await act(() => client.invalidateQueries({ queryKey: ["moving-in"], exact: true }));
    expect(await screen.findByText("Sign in with Plex to carry on")).toBeTruthy();
    expect(screen.queryByText(NOT_THEIRS)).toBeNull();
  });

  test("stopped after that, it still doesn't", async () => {
    const { client, tell } = await signInFor(
      "resume",
      move({ state: "needs_sign_in", run: run() }),
      move({ state: "needs_sign_in", signed_in: true, wrong_account: true, run: run() }),
    );
    // The sign-in goes with the move it was given to.
    tell(ended("stopped", { signed_in: false }));
    await act(() => client.invalidateQueries({ queryKey: ["moving-in"], exact: true }));
    expect(await screen.findByRole("heading", { level: 1, name: "Moving in stopped" })).toBeTruthy();
    expect(screen.queryByText(RESUMED)).toBeNull();
  });

  test("one that finds out later stops saying it carries on", async () => {
    const { client, tell } = await signInFor(
      "resume",
      move({ state: "needs_sign_in", run: run() }),
      move({ state: "running", signed_in: true, run: run() }),
    );
    expect(screen.getByText(RESUMED)).toBeTruthy();
    tell(move({ state: "needs_sign_in", signed_in: true, wrong_account: true, run: run() }));
    await act(() => client.invalidateQueries({ queryKey: ["moving-in"], exact: true }));
    expect(await screen.findByText(NOT_THEIRS)).toBeTruthy();
    expect(screen.queryByText(RESUMED)).toBeNull();
  });

  test.each([
    ["stopped", "Pick up where it stopped"],
    ["finished", "Move in again"],
  ])("a %s move isn't offered to go on with, whatever was known before", async (state, title) => {
    const { sent } = await signInFor("again", ended(state), ended(state, { wrong_account: true }));
    expect(at.current).toBe("/settings/moving-in/again");
    expect(screen.getByRole("heading", { level: 1, name: title })).toBeTruthy();
    expect(screen.getByText(NOT_THEIRS)).toBeTruthy();
    expect(screen.getByRole("button", ANOTHER)).toBeTruthy();
    expect(screen.queryByRole("button", { name: title === "Move in again" ? title : "Pick up" })).toBeNull();
    // Nor is its server chosen as another's.
    expect(sentTo(sent, "POST /api/v1/moving-in/plex/server")).toEqual([]);
  });

  test("picking one up, found out only as it's asked for, says so and stays", async () => {
    const sent = signedIn({
      [MOVE]: () => ({ status: 200, body: ended("stopped") }),
      [SIGN_IN]: () => ({ status: 200, body: { signed_in: true } }),
      "POST /api/v1/moving-in/plex/start": () => ({
        status: 422,
        body: { code: "plex_not_owned", message: "That Plex server isn't this account's own." },
      }),
    });
    start("/settings/moving-in/again");
    await press("Pick up");
    expect(await screen.findByText(NOT_THEIRS)).toBeTruthy();
    expect(at.current).toBe("/settings/moving-in/again");
    expect(screen.queryByText("That Plex server isn't this account's own.")).toBeNull();
    expect(screen.queryByRole("button", { name: "Pick up" })).toBeNull();
    expect(focused()).toBe(screen.getByRole("button", ANOTHER));
    expect(sentTo(sent, "POST /api/v1/moving-in/plex/start")).toHaveLength(1);
  });

  test("catching up, found out only as its server is chosen, says so", async () => {
    signedIn({
      [MOVE]: () => ({ status: 200, body: ended("finished") }),
      [SIGN_IN]: () => ({ status: 200, body: { signed_in: true } }),
      "POST /api/v1/moving-in/plex/server": () => ({
        status: 422,
        body: { code: "plex_not_owned", message: "That Plex server isn't this account's own." },
      }),
    });
    start("/settings/moving-in/again");
    expect(await screen.findByText(NOT_THEIRS)).toBeTruthy();
    expect(screen.getByRole("heading", { level: 1, name: "Move in again" })).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Move in again" })).toBeNull();
    // Nobody pressed anything, so the focus stays where it was.
    expect(focused()).toBe(document.body);
  });
});

test("done with problems: each person, what didn't come with where to look, and Undo through Backups", async () => {
  const done = progress({
    titles: { read: 900, found: 890, not_found: 10 },
    people: [
      {
        plex_user: "u-sam",
        name: "Sam",
        state: "read",
        becomes: "profile",
        profile: "p",
        watched: 400,
        resume_points: 12,
        ratings: 30,
        playlists: 2,
      },
      {
        plex_user: "u-kid",
        name: "Kids",
        state: "incomplete",
        becomes: "profile",
        profile: "p3",
        watched: 0,
        resume_points: 0,
        ratings: 0,
        playlists: 0,
        pin: "not_typed",
        why: "needs_pin",
      },
    ],
  });
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({
        state: "finished",
        signed_in: false,
        report: true,
        run: run({ step: "report", ended: minutes(40), progress: done }),
        undo: { backup: "b1", kind: "before_moving_in", run_kind: "first", started: minutes(0) },
      }),
    }),
    "GET /api/v1/server/backups": () => ({
      status: 200,
      body: {
        folder: "/data/backups",
        folder_is_default: true,
        daily_at: "03:00",
        time_zone: "UTC",
        keep_daily: 7,
        keep_weekly: 4,
        next: null,
        last_good: null,
        passphrase: null,
        running: null,
        watching: 0,
        backups: [],
        failures: [],
      },
    }),
  });
  const user = userEvent.setup();
  start("/settings/moving-in");
  expect(await screen.findByRole("heading", { name: "Moved in, with a few things to look at" })).toBeTruthy();
  expect(screen.getByText("400 watched, 12 in progress, 30 ratings, 2 playlists.")).toBeTruthy();
  expect(screen.getByText(/10 titles/)).toBeTruthy();
  expect(screen.getByText(/Kids' history didn't come: Plex needs their PIN/)).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Undo moving in…" }));
  await waitFor(() => expect(at.current).toBe("/settings/backups"));
  // The backup's gone from the list: Backups says so rather than restoring another.
  expect(await screen.findByText(/That backup isn't here any more/)).toBeTruthy();
});

test("the report: its sections, and the titles not found with why and what to do", async () => {
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({ state: "finished", report: true, run: run({ step: "report", ended: minutes(40) }) }),
    }),
    "GET /api/v1/moving-in/plex/report": () => ({
      status: 200,
      body: {
        run: "r1",
        kind: "first",
        server_name: "DS920",
        started: minutes(0),
        ended: minutes(40),
        backup: "b1",
        libraries: [
          {
            section: "1",
            title: "Movies",
            library: "lib-movies",
            made: false,
            titles: 900,
            found: 899,
            not_found: 1,
            titles_not_found: [{ kind: "movie", title: "Akira", year: 1988, why: "file_not_here" }],
            collections: 0,
            edited: 0,
            pictures: 0,
            markers: 0,
          },
        ],
        people: progress().people.map((p) =>
          p.name === "Robin" ? { ...p, not_kept: ["rating_gap", "libraries_closed", "filters_by_type", "limits"] } : p,
        ),
        titles: { read: 900, found: 899, not_found: 1 },
        steps: [{ step: "backup", started: minutes(0), ended: minutes(1) }],
        bring: { watch_history: true, collections_and_playlists: true, matches_and_edits: true, recording_rules: true },
        care: {
          collections: [
            {
              plex_key: "c1",
              section: "1",
              title: "Favourites",
              how: "smart",
              works: 12,
              not_found: 0,
              not_kept: [{ part: "userRating", why: "order", words: "Plex sorts by userRating" }],
            },
            {
              plex_key: "c2",
              section: "1",
              title: "Odd",
              how: "smart",
              works: 3,
              not_found: 0,
              not_kept: [{ part: "somethingNew", why: "order", words: "Plex sorts by somethingNew" }],
            },
          ],
          playlists: [
            {
              plex_key: "p1",
              plex_user: "u-robin",
              title: "Long",
              how: "manual",
              works: 5000,
              not_found: 0,
              problem: "catalog.playlists.tooManyEntries",
            },
            {
              plex_key: "p2",
              plex_user: "u-robin",
              title: "Since 2016",
              how: "smart",
              works: 4,
              not_found: 0,
              made_smart: true,
            },
          ],
          recording_rules: [],
          matches: {
            matched: 1234,
            changed: 3,
            kept_here: 1,
            not_kept: [
              { why: "unknown", count: 21, titles: ["Heat (1995)", "Ran (1985)"] },
              { why: "together", count: 1, titles: ["Dune"] },
              { why: "not_known_yet", count: 1, titles: ["Up (2009)"] },
            ],
          },
          edits: { fields: 0, works: 0, labeled: 3, kept_here: 0, not_kept: { labels: 2 } },
          artwork: { pictures: 0, kept_here: 0, overlays_left: 0, unreadable: 0 },
          markers: { copies: 0, had_own: 0, parts: 0 },
          problems: ["collections_unread", "markers_unread", "recording_rules_unread"],
          dates_added: 42,
        },
      },
    }),
  });
  start("/settings/moving-in/report?run=r1");
  expect(await screen.findByRole("dialog", { name: "Moving in: the report" })).toBeTruthy();
  expect(await screen.findByRole("heading", { level: 2, name: "People" })).toBeTruthy();
  for (const section of [
    "People",
    "Libraries",
    "Collections and playlists",
    "Edits and artwork",
    "Recording rules",
    "How long it took",
  ]) {
    expect(screen.getByRole("heading", { level: 2, name: section })).toBeTruthy();
  }
  expect(screen.getByText("42 titles keep the date they were added on Plex.")).toBeTruthy();
  expect(screen.getByText(/^2 titles had more labels than fit/)).toBeTruthy();
  // Plex's matches: how many, what stayed as chosen here, and what couldn't come, by why.
  const matched = "1,234 titles are matched as they were on Plex. 3 were matched to something else here before.";
  expect(screen.getByText(matched)).toBeTruthy();
  expect(screen.getByText("1 match made here was kept over Plex's.")).toBeTruthy();
  expect(
    screen.getByText(
      /^TMDB doesn't know what Plex matched 21 titles to\. .*: Heat \(1995\),? and Ran \(1985\) and 19 more\.$/,
    ),
  ).toBeTruthy();
  expect(screen.getByText(/^1 title on Plex is one with another here.*: Dune\.$/)).toBeTruthy();
  expect(screen.getByText("1 match didn't come over: Up (2009).")).toBeTruthy();
  const rules = screen.getByRole("region", { name: "Recording rules" });
  expect(within(rules).getByText("Plex wouldn't give its recording rules.")).toBeTruthy();
  expect(screen.getByText(/couldn't read some collections/)).toBeTruthy();
  expect(screen.getByText(/couldn't read some skip markers/)).toBeTruthy();
  expect(screen.getByText(/^Robin's playlist Long is full/)).toBeTruthy();
  expect(screen.getByText("Since 2016 came over before as it was listed, and is smart now.")).toBeTruthy();
  // Each person's plays, in a line of their own.
  expect(screen.getByText("950 plays in History. 4 more were of titles not found here.")).toBeTruthy();
  expect(screen.getByText("1 play in History.")).toBeTruthy();
  // Plex limits matched only nearly are one line, however many; a reason of its own keeps its line.
  expect(
    screen.getAllByText("Some of Robin's Plex limits didn't carry over exactly. Check them in Users."),
  ).toHaveLength(1);
  expect(
    screen.getByText(
      "Some libraries Plex shares with Robin aren't open to them here: they were left out, or hold more here than on Plex. Check Robin's limits.",
    ),
  ).toBeTruthy();
  expect(screen.getByText(/^Akira/)).toBeTruthy();
  expect(screen.getByText("Its file isn't in this library's folders here.")).toBeTruthy();
  expect(screen.getByText("Copy the file into the library's folders, then move in again.")).toBeTruthy();
  // A sort Bosh lacks: what happened, and Plex's sort in words, or as Plex writes one not known yet.
  expect(screen.getByText("Favourites: sorted by title. Bosh can't sort by your rating, as Plex did.")).toBeTruthy();
  expect(screen.getByText("Odd: sorted by title. Bosh can't sort by somethingNew, as Plex did.")).toBeTruthy();
});

test("opening an old move notification never shows a newer report", async () => {
  signedIn({
    "GET /api/v1/moving-in/plex/report": () => ({ status: 200, body: { run: "new" } }),
  });
  start("/settings/moving-in/report?run=old");
  expect(await screen.findByRole("heading", { name: "The report is gone" })).toBeTruthy();
  screen.getByRole("dialog").dispatchEvent(new Event("cancel", { cancelable: true }));
  await waitFor(() => expect(at.current).toBe("/settings/moving-in"));
});

test("a report from before matches came over says nothing of them", async () => {
  const { matches: _, ...care } = progress().care;
  const bring = {
    watch_history: true,
    collections_and_playlists: true,
    matches_and_edits: true,
    recording_rules: true,
  };
  signedIn({
    "GET /api/v1/moving-in/plex/report": () => ({
      status: 200,
      body: {
        run: "r1",
        kind: "first",
        server_name: "DS920",
        started: minutes(0),
        ended: minutes(40),
        libraries: [],
        people: [],
        titles: { read: 1, found: 1, not_found: 0 },
        steps: [],
        bring,
        care,
      },
    }),
  });
  start("/settings/moving-in/report");
  expect(await screen.findByRole("heading", { level: 2, name: "Edits and artwork" })).toBeTruthy();
  expect(screen.queryByText(/matched/)).toBeNull();
});

test("a report gone after its week says so", async () => {
  signedIn({
    "GET /api/v1/moving-in/plex/report": () => ({ status: 404, body: { code: "not_found", message: "Not found." } }),
  });
  start("/settings/moving-in/report");
  expect(await screen.findByRole("heading", { name: "The report is gone" })).toBeTruthy();
});

test("moving in again offers Plex's new libraries, and asks again for PINs not typed before", async () => {
  const caughtUp = progress({
    people: [
      {
        plex_user: "u-sam",
        name: "Sam",
        state: "read",
        becomes: "profile",
        profile: "p",
        watched: 400,
        resume_points: 12,
        ratings: 30,
        playlists: 2,
      },
      {
        plex_user: "u-kid",
        name: "Kids",
        state: "incomplete",
        becomes: "profile",
        profile: "p3",
        watched: 0,
        resume_points: 0,
        ratings: 0,
        playlists: 0,
        pin: "not_typed",
        why: "needs_pin",
      },
    ],
  });
  const sent = signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({
        state: "finished",
        signed_in: true,
        report: true,
        run: run({ step: "report", ended: minutes(40), progress: caughtUp }),
      }),
    }),
    "GET /api/v1/moving-in/plex/sign-in": () => ({
      status: 200,
      body: { signed_in: true, account: "simon@plex", server },
    }),
    "GET /api/v1/moving-in/plex/plan": () => ({
      status: 200,
      body: plan({
        libraries: [
          library(),
          library({
            section: "4",
            title: "Concerts",
            kind: "music",
            items: 30,
            status: "new",
            into: null,
            into_name: null,
          }),
        ],
      }),
    }),
    "POST /api/v1/moving-in/plex/start": () => ({ status: 200, body: run({ kind: "catch_up", step: "backup" }) }),
  });
  const user = userEvent.setup();
  start("/settings/moving-in/again");
  expect(await screen.findByRole("heading", { level: 1, name: "Move in again" })).toBeTruthy();
  const concerts = await screen.findByRole("switch", { name: "Bring Concerts" });
  expect(concerts.getAttribute("aria-checked")).toBe("false");
  await user.click(concerts);
  await user.type(screen.getByLabelText("Kids' Plex PIN"), "1234");
  await user.click(screen.getByRole("button", { name: "Move in again" }));
  await waitFor(() => expect(sentTo(sent, "POST /api/v1/moving-in/plex/start")).toHaveLength(1));
  expect(sentTo(sent, "POST /api/v1/moving-in/plex/start")[0]?.body).toMatchObject({
    again: true,
    libraries: [{ section: "4", bring: true }],
    people: [{ plex_user: "u-kid", pin: "1234" }],
  });
});

test("codes the client doesn't know yet are said generally, never dropped", () => {
  expect(stepName("backup")).toBe("The backup");
  expect(stepName("something_new")).toBe("A step");
  expect(notFoundWhy("not_identified").todo).toBe("Identify it from its page here, then move in again.");
  expect(notFoundWhy("odd").why).toBe("Bosh couldn't find it here.");
  expect(libraryProblem("folder_missing", "Anime")).toMatch(/^Anime's folder wasn't found here/);
  expect(personNotKept("libraries_closed", "Robin")).toBe(
    "Some libraries Plex shares with Robin aren't open to them here: they were left out, or hold more here than on Plex. Check Robin's limits.",
  );
  expect(personNotKept("something_new", "Robin")).toBe(
    "Some of Robin's Plex limits didn't carry over exactly. Check them in Users.",
  );
  expect(pinOutcome("had_one", "Kids")).toBe("Kids already had a PIN here, and kept it.");
  expect(pinOutcome("??", "Kids")).toBe("Kids' PIN: check it in Users.");
});

test("a catch-up whose server the server no longer has chosen asks to choose it again, and only then does", async () => {
  let chosen = 0;
  const sent = signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({
        state: "finished",
        signed_in: true,
        report: true,
        run: run({ step: "report", ended: minutes(40) }),
      }),
    }),
    "GET /api/v1/moving-in/plex/sign-in": () => ({
      status: 200,
      body: { signed_in: true, account: "simon@plex", server },
    }),
    "GET /api/v1/moving-in/plex/plan": () => ({ status: 200, body: plan() }),
    "POST /api/v1/moving-in/plex/server": () => {
      chosen += 1;
      return { status: 200, body: server };
    },
    "POST /api/v1/moving-in/plex/start": () => ({
      status: 409,
      body: { code: "conflict", message: "Choose the Plex server to move in from first." },
    }),
  });
  const user = userEvent.setup();
  start("/settings/moving-in/again");
  await user.click(await screen.findByRole("button", { name: "Move in again" }));
  expect(await screen.findByText("DS920 isn't chosen any more")).toBeTruthy();
  expect(screen.getByText(/Choose DS920 again, then choose Move in again\./)).toBeTruthy();
  expect(chosen).toBe(0);
  await user.click(screen.getByRole("button", { name: "Choose DS920 again" }));
  await waitFor(() => expect(chosen).toBe(1));
  expect(sentTo(sent, "POST /api/v1/moving-in/plex/server")[0]?.body).toEqual({ id: "m1" });
});

test("Done explains a limit mismatch even when everything else came over", async () => {
  const done = progress({
    people: [{ ...progress().people[0], not_kept: ["filters_by_type", "rating_gap"] }],
    titles: { read: 1, found: 1, not_found: 0 },
  });
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({ state: "finished", report: true, run: run({ step: "report", ended: minutes(40), progress: done }) }),
    }),
  });
  start("/settings/moving-in");
  expect(await screen.findByText(/Some of Sam's Plex limits/)).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "What didn't come" })).toBeNull();
});

test("Done doesn't warn of who was left out, nor of libraries that weren't on Plex", async () => {
  const [sam, robin] = progress().people;
  const done = progress({
    people: [
      { ...sam, not_kept: ["only_libraries_brought"] },
      { ...robin, state: "left_out", not_kept: ["rating_gap"] },
    ],
    titles: { read: 1, found: 1, not_found: 0 },
  });
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({ state: "finished", report: true, run: run({ step: "report", ended: minutes(40), progress: done }) }),
    }),
  });
  start("/settings/moving-in");
  expect(await screen.findByText(/Sam only opens the libraries you brought/)).toBeTruthy();
  expect(screen.getByRole("heading", { name: "Moved in" })).toBeTruthy();
});

test("Done says labels, matches and pictures were lost, not that everything came", async () => {
  const done = progress({ titles: { read: 1, found: 1, not_found: 0 } });
  done.care.matches.not_kept = [
    { why: "unknown", count: 2, titles: ["Heat (1995)", "Ran (1985)"] },
    { why: "not_asked", count: 1, titles: ["Up (2009)"] },
  ];
  done.care.edits.not_kept = { labels: 2 };
  done.care.artwork.unreadable = 1;
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({ state: "finished", report: true, run: run({ step: "report", ended: minutes(40), progress: done }) }),
    }),
  });
  start("/settings/moving-in");
  const lost = (await screen.findByText(/^2 titles had more labels than fit\./)).closest("li")!;
  expect(within(lost).getByRole("link").getAttribute("href")).toBe("/settings/moving-in/report#mv-r-edits");
  expect(lost.textContent).toMatch(/if a label hides them from someone/);
  expect(screen.getByText(/^3 titles couldn't take their matches from Plex\./)).toBeTruthy();
  expect(screen.getByText(/^Plex wouldn't give 1 picture\./)).toBeTruthy();
  expect(screen.queryByText(/Everything you chose came over/)).toBeNull();
});

test("Done names the playlists Plex wouldn't give the titles of", async () => {
  const done = progress({
    titles: { read: 1, found: 1, not_found: 0 },
    care: {
      ...progress().care,
      playlists: [
        { title: "Evening", how: "not_made", problem: "plex_unreadable", plex_user: "u-robin", plex_key: "1" },
      ],
    },
  });
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({ state: "finished", report: true, run: run({ step: "report", ended: minutes(40), progress: done }) }),
    }),
  });
  start("/settings/moving-in");
  expect(await screen.findByText(/couldn't read the titles in Robin's playlist Evening from Plex/)).toBeTruthy();
  expect(screen.queryByText(/Everything you chose came over/)).toBeNull();
  // Said once, not among those kept another way too.
  expect(screen.queryByRole("heading", { name: "What didn't come" })).toBeNull();
});

test("Done names full collections and playlists, and whose each playlist is", async () => {
  const care = {
    ...progress().care,
    collections: [
      { title: "Everything", how: "manual", problem: "catalog.collections.tooManyWorks", plex_key: "1", works: 10000 },
    ],
    playlists: ["u-sam", "u-robin", "u-gone"].map((plex_user) => ({
      title: "Long",
      how: "found_again",
      problem: "catalog.playlists.tooManyEntries",
      plex_user,
      plex_key: `${plex_user}-2`,
      works: 5000,
    })),
  };
  const done = progress({ titles: { read: 1, found: 1, not_found: 0 }, care });
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({ state: "finished", report: true, run: run({ step: "report", ended: minutes(40), progress: done }) }),
    }),
  });
  start("/settings/moving-in");
  const left = "is full, so some of its titles from Plex were left out.";
  expect(await screen.findByText(`Everything ${left} A collection holds up to 10,000.`)).toBeTruthy();
  expect(screen.getByText(`Sam's playlist Long ${left} A playlist holds up to 5,000.`)).toBeTruthy();
  expect(screen.getByText(`Robin's playlist Long ${left} A playlist holds up to 5,000.`)).toBeTruthy();
  // Someone the move no longer knows.
  expect(screen.getByText(`Long ${left} A playlist holds up to 5,000.`)).toBeTruthy();
  expect(screen.queryByText(/Everything you chose came over/)).toBeNull();
  expect(screen.queryByRole("heading", { name: "What didn't come" })).toBeNull();
});

test("a skipped Plays step and unread collections are explained while moving", async () => {
  const current = progress({
    steps: [{ step: "plays", ended: minutes(5), brought: {} }],
    care: {
      ...progress().care,
      problems: ["edits_unread"],
      collections: [{ title: "Shorts", how: "not_made", problem: "plex_unreadable", plex_key: "1" }],
    },
  });
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({ state: "running", run: run({ step: "artwork", progress: current }) }),
    }),
  });
  start("/settings/moving-in");
  expect(await screen.findByText("Not chosen")).toBeTruthy();
  expect(screen.getByText(/couldn't read some edits/)).toBeTruthy();
  expect(screen.getByText(/couldn't read the titles in Shorts/)).toBeTruthy();
});

test("a profile already here keeps its own limits, so Plex's aren't shown", async () => {
  choosing({
    "GET /api/v1/moving-in/plex/plan": () => {
      const body = plan();
      body.plan.people[1] = person({ becomes: "join", profile: "p-robin", profile_name: "Robin" });
      body.plan.people.push(
        person({
          plex_user: "u-again",
          name: "Kids",
          found_again: true,
          profile: "p-kids",
          profile_name: "Little ones",
        }),
      );
      return { status: 200, body };
    },
  });
  const user = userEvent.setup();
  start("/settings/moving-in/plan/people");
  const card = (await screen.findByText("Robin keeps its own limits here.")).closest("li")!;
  expect(within(card).queryByRole("list")).toBeNull();
  const again = screen.getByText("Little ones keeps its own limits here.").closest("li")!;
  expect(within(again).queryByRole("list")).toBeNull();
  // A new profile takes them.
  await user.selectOptions(within(card).getByRole("combobox"), "profile");
  expect(within(card).getByRole("list", { name: "Robin's limits from Plex" })).toBeTruthy();
  expect(within(card).queryByText(/keeps its own limits/)).toBeNull();
});

test("a long label in Plex's limits is cut, and heard whole", async () => {
  const long = "Not for anyone under sixteen, whatever the rating on the box says";
  choosing({
    "GET /api/v1/moving-in/plex/plan": () => {
      const body = plan();
      body.plan.people[1] = person({
        limits: { age: null, hidden: [long, "Scary"], shown: [], show: "as_well", not_kept: [], sections: null },
      });
      return { status: 200, body };
    },
  });
  start("/settings/moving-in/plan/people");
  const limits = await screen.findByRole("list", { name: "Robin's limits from Plex" });
  expect(within(limits).getByText("Not for anyone under sixteen, whatever…").getAttribute("aria-hidden")).toBe("true");
  expect(within(limits).getByText(long).className).toBe("sr-only");
});

test("only a profile shows the limits it will receive", async () => {
  choosing();
  const user = userEvent.setup();
  start("/settings/moving-in/plan/people");
  const card = (await screen.findByRole("list", { name: "Robin's limits from Plex" })).closest("li")!;
  const choice = within(card).getByRole("combobox");
  for (const next of ["account", "leave_out"]) {
    await user.selectOptions(choice, next);
    expect(within(card).queryByRole("list")).toBeNull();
  }
  await user.selectOptions(choice, "profile");
  expect(within(card).getByRole("list", { name: "Robin's limits from Plex" })).toBeTruthy();
});

describe("a PIN that's wrong takes focus to its field, read with what's wrong", () => {
  const kids = () => screen.getByLabelText("Kids' Plex PIN");
  const wrong = refused({ pin: "Plex says that isn't Kids' PIN." });

  test("checked while choosing: by its shape, and by Plex as often as it's refused", async () => {
    const it = held();
    choosing({ "POST /api/v1/moving-in/plex/pin": it.route });
    const { client } = start("/settings/moving-in/plan/people");
    await screen.findByLabelText("Kids' Plex PIN");
    await type("Kids' Plex PIN", "12");
    await press("Check with Plex");
    await waitFor(() => expect(focused()).toBe(kids()));
    expect(describedAs()).toMatch(/4 digits/);
    await type("Kids' Plex PIN", "99");
    // Someone who has gone on to something else isn't taken back.
    await press("Check with Plex");
    await it.sent();
    const elsewhere = goElsewhere();
    await it.answer(wrong);
    await settled(client);
    expect(focused()).toBe(elsewhere);
    for (let time = 0; time < 2; time++) {
      await press("Check with Plex");
      await it.answer(wrong);
      await settled(client);
      expect(focused()).toBe(kids());
      expect(describedAs()).toMatch(/Plex says that isn't Kids' PIN/);
    }
  });

  test("typed to move in again: by its shape, and by Plex as often as it's refused", async () => {
    const it = held();
    const left = { plex_user: "u-kid", name: "Kids", state: "incomplete", becomes: "profile", profile: "p3" };
    signedIn({
      "GET /api/v1/moving-in/plex": () => ({
        status: 200,
        body: move({
          state: "finished",
          signed_in: true,
          run: run({
            step: "report",
            ended: minutes(40),
            progress: progress({ people: [{ ...left, pin: "not_typed", why: "needs_pin" }] }),
          }),
        }),
      }),
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: true, server } }),
      "GET /api/v1/moving-in/plex/plan": () => ({ status: 200, body: plan() }),
      "POST /api/v1/moving-in/plex/start": it.route,
    });
    const { client } = start("/settings/moving-in/again");
    await type("Kids' Plex PIN", "12");
    await press("Move in again");
    await waitFor(() => expect(focused()).toBe(kids()));
    expect(describedAs()).toMatch(/4 digits/);
    await type("Kids' Plex PIN", "99");
    for (let time = 0; time < 2; time++) {
      await press("Move in again");
      await it.answer({
        status: 422,
        body: { code: "invalid", message: "No.", details: { fields: { people: "That isn't it." }, about: "u-kid" } },
      });
      await settled(client);
      expect(focused()).toBe(kids());
      expect(describedAs()).toMatch(/That isn't it\./);
    }
  });
});

describe("choosing the server", () => {
  const away = { id: "m1", name: "DS920", owned: true, reachable: false };
  const attic = { id: "m2", name: "Attic", owned: true, reachable: false };
  const page = () => {
    const it = held();
    let state: object = { signed_in: true, account: "sam@plex" };
    signedIn({
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: state }),
      "GET /api/v1/moving-in/plex/servers": () => ({ status: 200, body: [away, attic] }),
      "POST /api/v1/moving-in/plex/server": it.route,
    });
    const { client } = start("/settings/moving-in/server");
    return { ...it, client, end: () => (state = { signed_in: false }) };
  };
  const pick = async (name: RegExp) => userEvent.click(await screen.findByRole("radio", { name }));
  const refusedAddress = refused({ address: "Nothing answers there." });

  test("another picked isn't said to have no address, nor to be the one refused", async () => {
    const { answer, client } = page();
    await press("Continue with DS920");
    expect(await screen.findByText(/Enter DS920's address/)).toBeTruthy();
    await pick(/Attic/);
    expect(screen.queryByText(/Enter Attic's address/)).toBeNull();
    expect(screen.getByLabelText("Attic's address").getAttribute("aria-invalid")).toBeNull();
    await type("Attic's address", "192.168.1.21:32400");
    await press("Continue with Attic");
    await answer(refusedAddress);
    await settled(client);
    expect(focused()).toBe(screen.getByLabelText("Attic's address"));
    await pick(/DS920/);
    const picked = focused();
    expect(screen.queryByText("Nothing answers there.")).toBeNull();
    // Nor the first again, until it's sent again.
    await pick(/Attic/);
    expect(screen.queryByText("Nothing answers there.")).toBeNull();
    expect(focused()).not.toBe(screen.getByLabelText("Attic's address"));
    expect(picked).toBe(screen.getByRole("radio", { name: /DS920/ }));
  });

  test("nor, refused once another is picked, the one picked by then", async () => {
    const { answer, sent, client } = page();
    await type("DS920's address", "192.168.1.20:32400");
    await press("Continue with DS920");
    await sent();
    await pick(/Attic/);
    await answer({ status: 502, body: { code: "plex_unreachable", message: "Plex isn't answering." } });
    await settled(client);
    expect(screen.queryByText(/isn't answering$/)).toBeNull();
    expect(focused()).toBe(screen.getByRole("radio", { name: /Attic/ }));
  });

  test("nor is the first gone on with once it's answered: the one picked by then is, when it's continued with", async () => {
    const it = held();
    let chosen: object | null = null;
    const sent = choosing({
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: true, server: chosen } }),
      "GET /api/v1/moving-in/plex/servers": () => ({
        status: 200,
        body: [server, { ...attic, reachable: true }],
      }),
      "POST /api/v1/moving-in/plex/server": it.route,
      "GET /api/v1/moving-in/plex/plan": () => ({ status: 200, body: plan({ server: chosen }) }),
    });
    const { client } = start("/settings/moving-in/server");
    await press("Continue with DS920");
    await it.sent();
    await pick(/Attic/);
    const picked = focused();
    chosen = server;
    await it.answer({ status: 200, body: server });
    await settled(client);
    expect(at.current).toBe("/settings/moving-in/server");
    expect(screen.getByRole<HTMLInputElement>("radio", { name: /Attic/ }).checked).toBe(true);
    expect(focused()).toBe(picked);
    chosen = attic;
    await press("Continue with Attic");
    await it.answer({ status: 200, body: attic });
    expect(await screen.findByRole("heading", { level: 1, name: "Libraries on Attic" })).toBeTruthy();
    expect(sentTo(sent, "POST /api/v1/moving-in/plex/server").map((s) => s.body)).toEqual([{ id: "m1" }, { id: "m2" }]);
  });

  test.each(["connect", "connect/token"])("%s, to another account: the one before's aren't offered", async (path) => {
    const it = held();
    const sign = { status: 200, body: { signed_in: true, account: "kim@plex" } };
    signedIn({
      "GET /api/v1/moving-in/plex/sign-in": () => sign,
      "POST /api/v1/moving-in/plex/sign-in": () => sign,
      "GET /api/v1/moving-in/plex/servers": it.route,
    });
    const { client } = start("/settings/moving-in");
    await settled(client);
    client.setQueryData(["moving-in", "servers"], [server]);
    act(() => at.navigate(`/settings/moving-in/${path}`));
    if (path === "connect/token") {
      await type("Plex server address", "192.168.1.20:32400");
      await type("Plex token", "token");
      await press("Connect");
    }
    await it.sent();
    expect(at.current).toBe("/settings/moving-in/server");
    expect(screen.queryByRole("radio", { name: /DS920/ })).toBeNull();
    await it.answer({ status: 200, body: [{ ...attic, reachable: true }] });
    expect(await screen.findByRole("button", { name: "Continue with Attic" })).toBeTruthy();
  });

  test("the address typed for one isn't sent for another", async () => {
    const { sent, client, answer } = page();
    await type("DS920's address", "192.168.1.20:32400");
    await press("Continue with DS920");
    await sent();
    await pick(/Attic/);
    expect(screen.getByLabelText<HTMLInputElement>("Attic's address").value).toBe("");
    await answer({ status: 200, body: server });
    await settled(client);
    await press("Continue with Attic");
    expect(await screen.findByText(/Enter Attic's address/)).toBeTruthy();
    expect(at.current).toBe("/settings/moving-in/server");
    await pick(/DS920/);
    expect(screen.getByLabelText<HTMLInputElement>("DS920's address").value).toBe("192.168.1.20:32400");
  });

  test("picked again before the first is answered, it's gone on with", async () => {
    const { answer, sent, client } = page();
    await type("DS920's address", "192.168.1.20:32400");
    await press("Continue with DS920");
    await sent();
    await pick(/Attic/);
    await pick(/DS920/);
    await answer({ status: 200, body: server });
    await settled(client);
    expect(at.current).toBe("/settings/moving-in/plan/libraries");
  });

  test("the sign-in ended while it's open goes back to signing in", async () => {
    const { end, client } = page();
    await screen.findByRole("radio", { name: /DS920/ });
    end();
    await act(() => client.invalidateQueries({ queryKey: ["moving-in", "sign-in"] }));
    expect(await screen.findByRole("button", { name: "Sign in with Plex" })).toBeTruthy();
    expect(at.current).toBe("/settings/moving-in");
  });
});

describe("the Plex server chosen again as another tab switches profile", () => {
  const CHOOSE = "POST /api/v1/moving-in/plex/server";
  const finished = {
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({
        state: "finished",
        signed_in: true,
        report: true,
        run: run({ step: "report", ended: minutes(40) }),
      }),
    }),
    "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: true, account: "sam@plex" } }),
  };

  test("by the page itself, for a catch-up, isn't said to be lost", async () => {
    signedIn(finished);
    const { switchBefore, refused } = twoTabs();
    switchBefore(CHOOSE);
    const { client } = start("/settings/moving-in/again");
    await screen.findByRole("button", { name: "User menu for Kid" });
    await settled(client);
    expect(refused).toContain(CHOOSE);
    expect(screen.queryByText(DROPPED)).toBeNull();
  });

  test("nor for a plan a restart forgot", async () => {
    choicesFor("m1");
    signedIn({
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: true, account: "sam@plex" } }),
      "GET /api/v1/moving-in/plex/plan": () => ({
        status: 409,
        body: { code: "conflict", message: "Choose the Plex server to move in from first." },
      }),
    });
    const { switchBefore, refused } = twoTabs();
    switchBefore(CHOOSE);
    const { client } = start("/settings/moving-in/plan/libraries");
    await screen.findByRole("button", { name: "User menu for Kid" });
    await settled(client);
    expect(refused).toContain(CHOOSE);
    expect(screen.queryByText(DROPPED)).toBeNull();
  });

  test("by the person, is", async () => {
    signedIn({
      ...finished,
      [CHOOSE]: () => ({ status: 500, body: { code: "internal", message: "Something went wrong." } }),
    });
    const { switchBefore, refused } = twoTabs();
    start("/settings/moving-in/again");
    const again = await screen.findByRole("button", { name: "Try again" });
    switchBefore(CHOOSE);
    await userEvent.click(again);
    expect(await screen.findByText(DROPPED)).toBeTruthy();
    expect(refused).toContain(CHOOSE);
  });
});

describe("a server chosen, or signed in to with a token, while another's plan is open", () => {
  const sending = (path: string, fill: () => Promise<void>, answer: object) => ({ path, fill, answer });
  test.each([
    sending("server", () => press("Continue with DS920"), server),
    sending(
      "connect/token",
      async () => {
        await type("Plex server address", "192.168.1.20:32400");
        await type("Plex token", "token");
        await press("Connect");
      },
      { signed_in: true, server },
    ),
  ])("$path, left: the plan is asked for again, and is the new one's", async ({ path, fill, answer }) => {
    const it = held();
    const looked = held();
    let now = attic;
    choosing({
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: true, server: now } }),
      "GET /api/v1/moving-in/plex/servers": () => ({ status: 200, body: [server, attic] }),
      "GET /api/v1/moving-in/plex/plan": async (body, url) =>
        now === server ? looked.route(body, url) : { status: 200, body: plan({ server: now }) },
      "POST /api/v1/moving-in/plex/server": it.route,
      "POST /api/v1/moving-in/plex/sign-in": it.route,
    });
    const { client } = start(`/settings/moving-in/${path}`);
    await fill();
    await it.sent();
    act(() => at.navigate("/settings/moving-in/plan/libraries"));
    expect(await screen.findByRole("heading", { level: 1, name: /Attic/ })).toBeTruthy();
    now = server;
    await it.answer({ status: 200, body: answer });
    // Nothing of the one before is left to choose from meanwhile.
    await looked.sent();
    await waitFor(() => expect(screen.queryByRole("heading", { level: 1, name: /Attic/ })).toBeNull());
    await looked.answer({ status: 200, body: plan({ server: now }) });
    await settled(client);
    expect(await screen.findByRole("heading", { level: 1, name: /DS920/ })).toBeTruthy();
    expect(at.current).toBe("/settings/moving-in/plan/libraries");
  });
});

test("signed in again to go on, the choices are as they were, whichever server the token is for", async () => {
  const it = held();
  choosing({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({ state: "finished", signed_in: true, run: run({ step: "report", ended: minutes(40) }) }),
    }),
    "POST /api/v1/moving-in/plex/sign-in": it.route,
  });
  choicesFor("m2");
  const { client } = start("/settings/moving-in/connect/token", { state: { after: "again" } });
  await type("Plex server address", "192.168.1.20:32400");
  await type("Plex token", "token");
  await press("Connect");
  await it.answer({ status: 200, body: { signed_in: true, server } });
  await settled(client);
  expect(at.current).toBe("/settings/moving-in/again");
  expect(JSON.parse(sessionStorage.getItem("bosh-moving-in")!)).toMatchObject({ server: "m2" });
});

describe("signed in again for choices already made", () => {
  const KEPT = "Signed in with Plex. Your choices are as you left them.";
  const PLAN = "GET /api/v1/moving-in/plex/plan";
  const SIGN_IN = "GET /api/v1/moving-in/plex/sign-in";
  const kept = () => JSON.parse(sessionStorage.getItem("bosh-moving-in")!);
  const anime = { bring: false };
  /** DS920's choices, made and looked through, in a tab whose sign-in the server has since forgotten. */
  const made = () => {
    choicesFor("m1");
    keepPlan(plan().plan as unknown as Plan);
    chooseLibrary("2", anime, { bring: true });
  };
  /** Signs in by the token's form, for a server whose sections are numbered as DS920's are. */
  const signInTo = async (chosen: object) => {
    const it = held();
    let now: object | null = null;
    signedIn({
      [SIGN_IN]: () => ({ status: 200, body: { signed_in: now !== null, server: now } }),
      [PLAN]: () => ({ status: 200, body: plan({ server: now }) }),
      "POST /api/v1/moving-in/plex/sign-in": it.route,
    });
    made();
    const { client } = start("/settings/moving-in/connect/token", { state: { after: "keep" } });
    await type("Plex server address", "192.168.1.20:32400");
    await type("Plex token", "token");
    await press("Connect");
    now = chosen;
    await it.answer({ status: 200, body: { signed_in: true, server: chosen } });
    return client;
  };

  test("with a token for another server, its own start over, and none are said to be as they were", async () => {
    const client = await signInTo(attic);
    expect(await screen.findByRole("heading", { level: 1, name: "Libraries on Attic" })).toBeTruthy();
    await settled(client);
    expect(at.current).toBe("/settings/moving-in/plan/libraries");
    expect(screen.queryByText(KEPT)).toBeNull();
    // Attic's section 2 isn't DS920's.
    expect(kept()).toMatchObject({ server: "m2", libraries: {}, people: {} });
  });

  test("with a token for the same one, they're as they were, and said to be", async () => {
    const client = await signInTo(server);
    expect(await screen.findByText(KEPT)).toBeTruthy();
    await settled(client);
    expect(at.current).toBe("/settings/moving-in/plan/check");
    expect(kept()).toMatchObject({ server: "m1", libraries: { 2: anime } });
  });

  // Plex's page signs in to an account, and the server is chosen again by the page.
  test.each([
    ["that has the server, they're as they were", true],
    ["without the server, another is asked for", false],
  ])("on Plex's page, to an account %s", async (_, has) => {
    let chosen = false;
    const sent = signedIn({
      [SIGN_IN]: () => ({ status: 200, body: { signed_in: true, server: chosen ? server : null } }),
      [PLAN]: () =>
        chosen
          ? { status: 200, body: plan() }
          : { status: 409, body: { code: "conflict", message: "Choose the Plex server to move in from first." } },
      "GET /api/v1/moving-in/plex/servers": () => ({ status: 200, body: [has ? server : attic] }),
      "POST /api/v1/moving-in/plex/server": () => {
        chosen = has;
        return has
          ? { status: 200, body: server }
          : { status: 422, body: { code: "invalid", message: "That server isn't one of yours." } };
      },
    });
    made();
    // DS920's plan, still held from before.
    const { client } = start("/settings/moving-in");
    await settled(client);
    client.setQueryData(["moving-in", "plan"], plan());
    act(() => at.navigate("/settings/moving-in/connect", { state: { after: "keep" } }));
    await waitFor(() => expect(at.current).toBe(`/settings/moving-in/${has ? "plan/check" : "server"}`));
    await settled(client);
    expect(sentTo(sent, "POST /api/v1/moving-in/plex/server")[0]?.body).toEqual({ id: "m1" });
    if (has) {
      expect(await screen.findByText(KEPT)).toBeTruthy();
      expect(kept()).toMatchObject({ server: "m1", libraries: { 2: anime } });
    } else {
      expect(await screen.findByRole("button", { name: "Continue with Attic" })).toBeTruthy();
      expect(screen.queryByText(KEPT)).toBeNull();
    }
  });

  test("a plan of another server than theirs starts them over", async () => {
    // Signed in to Attic to move in again: DS920's choices stay until there's a plan they aren't for.
    signedIn({
      [SIGN_IN]: () => ({ status: 200, body: { signed_in: true, server: attic } }),
      [PLAN]: () => ({ status: 200, body: plan({ server: attic }) }),
    });
    made();
    const { client } = start("/settings/moving-in/plan/libraries");
    expect(await screen.findByRole("heading", { level: 1, name: /Attic/ })).toBeTruthy();
    await settled(client);
    expect(kept()).toMatchObject({ server: "m2", libraries: {}, people: {} });
  });
});

test("moving in again never offers another server's libraries", async () => {
  const it = held();
  let chosen = attic;
  signedIn({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: move({ state: "finished", signed_in: true, run: run({ step: "report", ended: minutes(40) }) }),
    }),
    "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: true, server: chosen } }),
    "GET /api/v1/moving-in/plex/plan": it.route,
    "POST /api/v1/moving-in/plex/server": () => {
      chosen = server;
      return { status: 200, body: server };
    },
  });
  const { client } = start("/settings/moving-in");
  await settled(client);
  client.setQueryData(["moving-in", "plan"], plan({ server: attic }));
  act(() => at.navigate("/settings/moving-in/again"));
  // DS920 is chosen again, and looked through; Attic's Anime isn't its.
  await it.sent();
  expect(screen.getByText("Looking through DS920…")).toBeTruthy();
  expect(screen.queryByRole("switch", { name: "Bring Anime" })).toBeNull();
  await it.answer({ status: 200, body: plan() });
  await settled(client);
  expect(await screen.findByRole("switch", { name: "Bring Anime" })).toBeTruthy();
});

test("a plan's step gone back to while the move starts goes to the move, not to a sign-in ended", async () => {
  const it = held();
  let started = false;
  choosing({
    "GET /api/v1/moving-in/plex": () => ({
      status: 200,
      body: started ? move({ state: "running", signed_in: true, run: run() }) : move({ signed_in: true }),
    }),
    "GET /api/v1/moving-in/plex/plan": () =>
      started
        ? { status: 409, body: { code: "plex_signed_out", message: "Sign in with Plex first." } }
        : { status: 200, body: plan({ libraries: [library()] }) },
    "POST /api/v1/moving-in/plex/start": it.route,
  });
  const { client } = start("/settings/moving-in/plan/check");
  await press("Move in now");
  await it.sent();
  act(() => at.navigate("/settings/moving-in/plan/people"));
  await screen.findByRole("heading", { level: 1, name: "People on DS920" });
  started = true;
  await it.answer({ status: 202, body: run() });
  await settled(client);
  // Still theirs, until it's asked for again.
  await act(() => client.invalidateQueries({ queryKey: ["moving-in", "plan"] }));
  await waitFor(() => expect(at.current).toBe("/settings/moving-in"));
});

describe("what's typed after it was sent isn't what was refused", () => {
  const form = async () => {
    const it = held();
    signedIn({ "POST /api/v1/moving-in/plex/sign-in": it.route });
    const { client } = start("/settings/moving-in/connect/token");
    await type("Plex server address", "192.168.1.20:32400");
    await type("Plex token", "token");
    await press("Connect");
    await it.sent();
    return { ...it, client };
  };
  const noToken = { status: 422, body: { code: "plex_refused", message: "Plex refused the token." } };
  const marked = (label: string) => screen.getByLabelText(label).getAttribute("aria-invalid") === "true";

  test("a token put right while it asked isn't marked, and why is said", async () => {
    const { answer, client } = await form();
    await type("Plex token", "2");
    await answer(noToken);
    await settled(client);
    expect(screen.getAllByText(/Plex didn't accept that token/)).toHaveLength(1);
    expect(marked("Plex token")).toBe(false);
    // Sent as it is now, it is.
    await press("Connect");
    await answer(noToken);
    await settled(client);
    expect(marked("Plex token")).toBe(true);
    expect(screen.getAllByText(/Plex didn't accept that token/)).toHaveLength(1);
    await type("Plex token", "3");
    expect(marked("Plex token")).toBe(false);
    expect(screen.queryByText(/Plex didn't accept that token/)).toBeNull();
  });

  test("nor an address", async () => {
    const { answer, client } = await form();
    await type("Plex server address", "0");
    await answer(refused({ address: "That address can't be used." }));
    await settled(client);
    expect(marked("Plex server address")).toBe(false);
    expect(screen.getByText("That address can't be used.")).toBeTruthy();
  });

  test("one that doesn't answer is named as it was sent", async () => {
    const { answer, client } = await form();
    await type("Plex server address", "0");
    await answer({ status: 503, body: { code: "plex_unreachable", message: "Plex can't be reached." } });
    await settled(client);
    expect(screen.getByText("Plex isn't answering at 192.168.1.20:32400")).toBeTruthy();
  });

  test("nor the address of a server Plex can't find", async () => {
    const it = held();
    signedIn({
      "GET /api/v1/moving-in/plex/sign-in": () => ({ status: 200, body: { signed_in: true } }),
      "GET /api/v1/moving-in/plex/servers": () => ({ status: 200, body: [{ ...server, reachable: false }] }),
      "POST /api/v1/moving-in/plex/server": it.route,
    });
    const { client } = start("/settings/moving-in/server");
    await type("DS920's address", "192.168.1.20:32400");
    await press("Continue with DS920");
    await it.sent();
    await type("DS920's address", "0");
    await it.answer(refused({ address: "Nothing answers there." }));
    await settled(client);
    expect(marked("DS920's address")).toBe(false);
    expect(screen.getByText("Nothing answers there.")).toBeTruthy();
    await press("Continue with DS920");
    await it.answer(refused({ address: "Nothing answers there." }));
    await settled(client);
    expect(marked("DS920's address")).toBe(true);
    expect(screen.getAllByText("Nothing answers there.")).toHaveLength(1);
  });
});
