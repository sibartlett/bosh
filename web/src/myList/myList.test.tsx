import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetTakenUp, settleSaves } from "../askedAs";
import { nowWatching } from "../signin/session";
import { at, DROPPED, kid, LEFT_BEHIND, me, serve, start, twoTabs, type Route, noFacts } from "../testing";
import { starShort, starWords } from "./myList";

vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => {
  localStorage.clear();
  forgetTakenUp();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const movies = { id: "l1", name: "Movies", kind: "movies" };

const tenet = {
  id: "w1",
  kind: "movie",
  title: "Tenet",
  year: 2020,
  genres: [],
  origin: "provider",
  available: true,
  watched: false,
  library: movies,
  ids: [],
  credits: [],
  copies: [],
  in_my_list: false,
  listable: true,
  rating: null,
  ...noFacts,
};

const card = (id: string, title: string) => ({
  id,
  kind: "movie",
  title,
  year: 2020,
  copies: 1,
  available: true,
  origin: "provider",
  ids: [],
  watched: false,
});

function signedIn(routes: Record<string, Route> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    ...routes,
  });
}

test("a rating reads as stars, in words and short", () => {
  expect([0, 1, 2, 3, 9, 10].map(starWords)).toEqual([
    "Not rated",
    "Half a star",
    "1 star",
    "1 and a half stars",
    "4 and a half stars",
    "5 stars",
  ]);
  expect([1, 2, 9, 10].map(starShort)).toEqual(["½", "1", "4½", "5"]);
});

test("My List on a film's page puts it in the list and takes it out", async () => {
  let listed = false;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, in_my_list: listed } }),
    "PUT /api/v1/works/w1/my-list": (body) => {
      const was = listed;
      listed = (body as { listed: boolean }).listed;
      return { status: 200, body: { listed, was_listed: was } };
    },
  });
  const user = userEvent.setup();
  start("/works/w1");
  const button = await screen.findByRole("button", { name: "My List" });
  expect(button.getAttribute("aria-pressed")).toBe("false");
  await user.click(button);
  const pressed = await screen.findByRole("button", { name: "In My List" });
  expect(pressed.getAttribute("aria-pressed")).toBe("true");
  expect(sent.filter((s) => s.route === "PUT /api/v1/works/w1/my-list").map((s) => s.body)).toEqual([{ listed: true }]);
  await user.click(pressed);
  await waitFor(() =>
    expect(screen.getByRole("button", { name: "My List" }).getAttribute("aria-pressed")).toBe("false"),
  );
  expect(listed).toBe(false);
});

test("a page the server says My List can't hold can be rated but has no My List", async () => {
  // The server decides (an episode, a season, an extra), not the kind.
  signedIn({ "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, kind: "episode", listable: false } }) });
  start("/works/w1");
  expect(await screen.findByRole("button", { name: "Rate Your rating: Not rated" })).toBeTruthy();
  expect(screen.queryByRole("button", { name: "My List" })).toBeNull();
});

test("a failed change to My List puts the button back and says why", async () => {
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: tenet }),
    "PUT /api/v1/works/w1/my-list": () => ({
      status: 500,
      body: { code: "internal", message: "The change couldn't be kept." },
    }),
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "My List" }));
  expect(await screen.findByText("The change couldn't be kept.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "My List" }).getAttribute("aria-pressed")).toBe("false");
});

test("the rating opens five stars that keys move half a star at a time", async () => {
  let rating: number | null = null;
  const sent = signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, rating } }),
    "PUT /api/v1/works/w1/rating": (body) => {
      const was = rating;
      rating = (body as { rating: number | null }).rating;
      return { status: 200, body: { rating, was_rating: was } };
    },
  });
  const user = userEvent.setup();
  start("/works/w1");
  const chip = await screen.findByRole("button", { name: "Rate Your rating: Not rated" });
  expect(chip.getAttribute("title")).toBe("Your rating");
  expect([...chip.classList]).toEqual(["sheet-secondary", "rate-chip"]);
  await user.click(chip);
  const menu = screen.getByRole("dialog", { name: "Your rating for Tenet" });
  const stars = within(menu).getByRole("slider", { name: "Your rating" });
  await waitFor(() => expect(document.activeElement).toBe(stars));
  expect(stars.getAttribute("aria-valuetext")).toBe("Not rated");
  // 4 gives four stars; Right adds half a star.
  await user.keyboard("4");
  await user.keyboard("{ArrowRight}");
  await waitFor(() => expect(stars.getAttribute("aria-valuetext")).toBe("4 and a half stars"));
  expect(stars.getAttribute("aria-valuenow")).toBe("9");
  await waitFor(() => expect(rating).toBe(9));
  // The last written is the last chosen.
  const ratings = sent
    .filter((s) => s.route === "PUT /api/v1/works/w1/rating")
    .map((s) => (s.body as { rating: number }).rating);
  expect(ratings.at(-1)).toBe(9);
  // Enter closes it, and focus goes back to the button, which says the rating.
  await user.keyboard("{Enter}");
  expect(screen.queryByRole("dialog", { name: "Your rating for Tenet" })).toBeNull();
  const rated = screen.getByRole("button", { name: "4½ Your rating: 4 and a half stars" });
  expect(document.activeElement).toBe(rated);
  expect(rated.querySelector("b")!.textContent).toBe("4½");
  // A rated chip is marked so, apart from its other classes.
  expect([...rated.classList]).toEqual(["sheet-secondary", "rate-chip", "is-rated"]);

  // Clear rating, and 0 clears too.
  await user.click(rated);
  await user.click(within(screen.getByRole("dialog")).getByRole("button", { name: "Clear rating" }));
  await waitFor(() => expect(rating).toBeNull());
  await user.keyboard("{End}");
  await waitFor(() => expect(rating).toBe(10));
  await user.keyboard("0");
  await waitFor(() => expect(rating).toBeNull());
});

test("clicking a star's half sets the rating and closes the menu; clicking it again clears it", async () => {
  let rating: number | null = 6;
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: { ...tenet, rating } }),
    "PUT /api/v1/works/w1/rating": (body) => {
      rating = (body as { rating: number | null }).rating;
      return { status: 200, body: { rating, was_rating: null } };
    },
  });
  const user = userEvent.setup();
  start("/works/w1");
  await user.click(await screen.findByRole("button", { name: "3 Your rating: 3 stars" }));
  const stars = within(screen.getByRole("dialog")).getByRole("slider");
  const second = stars.querySelectorAll<HTMLElement>(".star")[1] as HTMLElement;
  vi.spyOn(second, "getBoundingClientRect").mockReturnValue({
    left: 100,
    width: 40,
    top: 0,
    height: 40,
    right: 140,
    bottom: 40,
    x: 100,
    y: 0,
    toJSON: () => ({}),
  });
  // Pointing at a star previews it, marked apart from the slider's own class.
  fireEvent.pointerMove(second, { clientX: 105 });
  expect([...stars.classList]).toEqual(["my-stars", "is-hover"]);
  fireEvent.pointerLeave(stars);
  expect([...stars.classList]).toEqual(["my-stars"]);
  // Its left half: one point, so a star and a half.
  fireEvent.click(second, { clientX: 105 });
  await waitFor(() => expect(rating).toBe(3));
  expect(screen.queryByRole("dialog")).toBeNull();
  await user.click(screen.getByRole("button", { name: "1½ Your rating: 1 and a half stars" }));
  const again = within(screen.getByRole("dialog"))
    .getByRole("slider")
    .querySelectorAll<HTMLElement>(".star")[1] as HTMLElement;
  vi.spyOn(again, "getBoundingClientRect").mockReturnValue({
    left: 100,
    width: 40,
    top: 0,
    height: 40,
    right: 140,
    bottom: 40,
    x: 100,
    y: 0,
    toJSON: () => ({}),
  });
  fireEvent.click(again, { clientX: 105 });
  await waitFor(() => expect(rating).toBeNull());
});

test("My List's page lists the works saved, and says so when there are none", async () => {
  let items = [card("w1", "Tenet"), card("w2", "Heat")];
  signedIn({ "GET /api/v1/my-list": () => ({ status: 200, body: { items, total: items.length } }) });
  start("/my-list");
  expect(await screen.findByRole("heading", { level: 1, name: "My List" })).toBeTruthy();
  expect(await screen.findByText("2 titles")).toBeTruthy();
  expect(screen.getByRole("link", { name: /Tenet/ }).getAttribute("href")).toBe("/works/w1");
  // The sidebar marks it.
  const nav = screen.getByRole("navigation", { name: "Main navigation" });
  expect(within(nav).getByRole("link", { name: "My List" }).getAttribute("aria-current")).toBe("page");
  cleanup();
  items = [];
  signedIn({ "GET /api/v1/my-list": () => ({ status: 200, body: { items, total: 0 } }) });
  start("/my-list");
  expect(await screen.findByText("Your list is empty")).toBeTruthy();
});

test("Home's My List shelf opens the whole list", async () => {
  signedIn({
    "GET /api/v1/home": () => ({
      status: 200,
      body: { rows: [{ kind: "my_list", title: "My List", items: [card("w1", "Tenet")] }] },
    }),
    "GET /api/v1/my-list": () => ({ status: 200, body: { items: [card("w1", "Tenet")], total: 1 } }),
  });
  const user = userEvent.setup();
  start("/");
  const shelf = await screen.findByRole("region", { name: "My List" });
  expect(within(shelf).getByRole("link", { name: /Tenet/ })).toBeTruthy();
  await user.click(within(shelf).getByRole("link", { name: "All of My List" }));
  expect(at.current).toBe("/my-list");
});

test.each([
  {
    what: "My List pressed again",
    route: "PUT /api/v1/works/w1/my-list",
    press: async () => {
      fireEvent.click(screen.getByRole("button", { name: "My List" }));
      fireEvent.click(await screen.findByRole("button", { name: "In My List" }));
    },
  },
  {
    what: "another rating chosen",
    route: "PUT /api/v1/works/w1/rating",
    press: async () => {
      fireEvent.click(screen.getByRole("button", { name: "Rate Your rating: Not rated" }));
      const stars = await screen.findByRole("slider");
      fireEvent.keyDown(stars, { key: "4" });
      fireEvent.keyDown(stars, { key: "2" });
    },
  },
])("$what while the first is sent is never the next profile's, and says it wasn't saved", async ({ route, press }) => {
  let answer = () => {};
  const pressed = new Promise<void>((resolve) => (answer = resolve));
  const first = async (body: unknown) => {
    await pressed;
    return { status: 200, body };
  };
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: tenet }),
    "PUT /api/v1/works/w1/my-list": () => first({ listed: true }),
    "PUT /api/v1/works/w1/rating": () => first({ rating: 8 }),
  });
  const { done, switchAfter } = twoTabs();
  const { client } = start("/works/w1");
  await screen.findByRole("button", { name: "My List" });
  switchAfter(route, client);
  await press();
  answer();
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  expect(done.filter((change) => change.endsWith(route))).toEqual([`Sam: ${route}`]);
});

/** Tenet's page, the first change to My List refused, or its answer lost, once `answer` is called; `sent`, how many were. */
async function refusing(lost = false) {
  let answer!: () => void;
  const asked = new Promise<void>((done) => (answer = done));
  const sent: unknown[] = [];
  signedIn({
    "GET /api/v1/works/w1": () => ({ status: 200, body: tenet }),
    "PUT /api/v1/works/w1/my-list": async (body) => {
      sent.push(body);
      if (sent.length > 1) return { status: 200, body: { listed: (body as { listed: boolean }).listed } };
      await asked;
      if (lost) throw new TypeError("Failed to fetch");
      return { status: 422, body: { code: "invalid", message: "No." } };
    },
  });
  const { client } = start("/works/w1");
  fireEvent.click(await screen.findByRole("button", { name: "My List" }));
  return { answer, client, sent };
}

test("lost once a switch made here went ahead without it, it's said not to be saved", async () => {
  const { answer, client } = await refusing(true);
  act(() => nowWatching(client, kid as Parameters<typeof nowWatching>[1]));
  expect(screen.queryByText(LEFT_BEHIND)).toBeNull();
  answer();
  expect(await screen.findByText(LEFT_BEHIND)).toBeTruthy();
});

test("refused, but taken back meanwhile, it stops no switch", async () => {
  const { answer, sent } = await refusing();
  fireEvent.click(await screen.findByRole("button", { name: "In My List" }));
  const settling = settleSaves();
  answer();
  await expect(settling).resolves.toBeUndefined();
  expect(sent).toHaveLength(1);
});

test("its answer lost, what's chosen meanwhile is sent, as the server may hold either", async () => {
  const { answer, sent } = await refusing(true);
  fireEvent.click(await screen.findByRole("button", { name: "In My List" }));
  answer();
  await waitFor(() => expect(sent).toEqual([{ listed: true }, { listed: false }]));
});
