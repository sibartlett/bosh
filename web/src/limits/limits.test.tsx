import { cleanup, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { stopTv, turnOnTv } from "../shell/tv";
import { events, serve, start, type Handler } from "../testing";
import {
  ageOf,
  birthdayAge,
  birthdayFor,
  countryInWords,
  nextBirthday,
  ratingAge,
  ratingWithin,
  useRatingChange,
  type RatingSystem,
} from "./data";
import { forgetLabelsOpened, labelsLine } from "./Labels";
import { forgetSeesOpened } from "./SeesPanel";
import { limitsServer, ratings } from "./testing";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.settings(), pages.account()]);

const ACCOUNT = "a0000000-0000-4000-8000-000000000001";
const SIMON = "p0000000-0000-4000-8000-000000000001";
const KIDS = "p0000000-0000-4000-8000-000000000002";
const PRIYA_A = "a0000000-0000-4000-8000-000000000003";
const PRIYA = "p0000000-0000-4000-8000-000000000004";
const MILA = "p0000000-0000-4000-8000-000000000005";

const profile = (id: string, account: string, name: string, more: Record<string, unknown> = {}) => ({
  id,
  account,
  name,
  role: "member",
  main: false,
  has_pin: false,
  subtitles: "foreign",
  picture: null,
  created: "2026-10-02T09:12:00Z",
  ...more,
});
const simonA = {
  id: ACCOUNT,
  name: "simon",
  home: true,
  password_change_needed: false,
  two_step: false,
  two_step_required: false,
  created: "2026-10-02T09:12:00Z",
  profiles: [profile(SIMON, ACCOUNT, "Simon", { role: "owner", main: true }), profile(KIDS, ACCOUNT, "Kids")],
};
const owner = {
  account: { id: ACCOUNT, name: "simon", password_change_needed: false },
  profile: { id: SIMON, name: "Simon", role: "owner", main: true },
};
const priyaMe = {
  account: { id: PRIYA_A, name: "priya.n", password_change_needed: false },
  profile: { id: PRIYA, name: "Priya", role: "member", main: true },
};
const milaMe = {
  account: { id: PRIYA_A, name: "priya.n", password_change_needed: false },
  profile: { id: MILA, name: "Mila", role: "member", main: false },
};
const movies = { id: "l1", name: "Movies", kind: "movies", hidden: false };
const kidsMovies = { id: "l2", name: "Kids Movies", kind: "movies", hidden: false };

function signedIn(routes: Record<string, Handler>, who: unknown = owner, libraries: unknown[] = [movies, kidsMovies]) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: libraries } }),
    "GET /api/v1/accounts": () => ({ status: 200, body: [simonA] }),
    [`GET /api/v1/accounts/${ACCOUNT}`]: () => ({ status: 200, body: simonA }),
    "GET /api/v1/invitations": () => ({ status: 200, body: [] }),
    ...routes,
  });
}

/** A country whose youngest rating isn't for all ages. */
const portugal = {
  country: "PT",
  ratings: [3, 4, 6, 12, 14, 16, 18].map((age) => ({ rating: `M/${age}`, age })),
};

const puts = (sent: { route: string; body: unknown }[], id = KIDS) =>
  sent.filter((s) => s.route === `PUT /api/v1/profiles/${id}/limits`).map((s) => s.body as Record<string, unknown>);
const kidsPage = `/settings/users/a/${ACCOUNT}/${KIDS}`;

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
  vi.useFakeTimers({ toFake: ["Date"], now: new Date("2026-11-25T12:00:00Z") });
});

afterEach(() => {
  forgetLabelsOpened();
  forgetSeesOpened();
  vi.useRealTimers();
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("an age limit comes down to an age, however it's set", () => {
  const now = { year: 2026, month: 11 };
  const systems = ratings.items;
  expect(ageOf(null, systems, now)).toBeNull();
  expect(ageOf({ how: "age", age: 12 }, systems, now)).toBe(12);
  expect(ageOf({ how: "rating", country: "GB", rating: "12A" }, systems, now)).toBe(12);
  expect(ageOf({ how: "rating", country: "US", rating: "PG" }, systems, now)).toBe(10);
  // A rating the table doesn't know holds to all ages, as the server reads it.
  expect(ageOf({ how: "rating", country: "GB", rating: "X" }, systems, now)).toBe(0);
  // A birthday goes up on the first of its month, and stops at 21.
  expect(birthdayAge(3, 2017, now)).toBe(9);
  expect(birthdayAge(11, 2017, now)).toBe(9);
  expect(birthdayAge(12, 2017, now)).toBe(8);
  expect(birthdayAge(1, 2005, now)).toBe(null);
  // One made for an age gives it, short of 21, which would be no limit.
  expect([0, 9, 20, 21].map((age) => ageOf({ how: "birthday", ...birthdayFor(age, now) }, systems, now))).toEqual([
    0, 9, 20, 20,
  ]);
  expect(nextBirthday(3, 2017, now)).toEqual({ at: new Date(Date.UTC(2027, 2, 1)), to: 10 });
  expect(nextBirthday(3, 2006, now)).toEqual({ at: new Date(Date.UTC(2027, 2, 1)), to: null });
  expect(ratingWithin(systems[0], 13)).toBe("12A");
  expect(ratingWithin(systems[0], 0)).toBe("U");
  // Of several for one age, the one that names it, else the first, as the server picks.
  const au = {
    country: "AU",
    ratings: [
      { rating: "M", age: 15 },
      { rating: "MA15+", age: 15 },
    ],
  };
  expect(ratingWithin(au, 16)).toBe("MA15+");
  const gb = {
    country: "GB",
    ratings: [
      { rating: "18", age: 18 },
      { rating: "R18", age: 18 },
    ],
  };
  expect(ratingWithin(gb, 20)).toBe("18");
  // None is within an age below a country's youngest.
  expect([0, 2, 3, 21].map((age) => ratingWithin(portugal, age))).toEqual([null, null, "M/3", "M/18"]);
});

/** A rating limit as its two choices change it, each from what the one before gave. */
function changing(systems: RatingSystem[], start: { country: string; rating: string }, most?: number) {
  let age = ratingAge(systems, start.country, start.rating) ?? 0;
  const { result, rerender } = renderHook((shown) => useRatingChange(systems, shown, age, most), {
    initialProps: start,
  });
  return (how: "toCountry" | "toRating", value: string) => {
    const to = result.current[how](value);
    // None chosen leaves the age as it was.
    age = ratingAge(systems, to.country, to.rating) ?? age;
    rerender(to);
    return to;
  };
}

test("another country's ratings never loosen a limit, and going back gives the rating that was there (#491)", () => {
  // Two names for an age, as the server's table has them, and the one country whose youngest isn't for all ages.
  const [u, pg, twelveA, ...older] = ratings.items[0]!.ratings;
  const gb = { country: "GB", ratings: [u!, pg!, twelveA!, { rating: "12", age: 12 }, ...older] };
  const systems = [gb, ratings.items[1]!, portugal];
  const ageIn = (r: { country: string; rating: string }) => ratingAge(systems, r.country, r.rating);
  for (const from of systems)
    for (const { rating, age } of from.ratings)
      for (const { country, ratings: theirs } of systems.filter((s) => s !== from)) {
        const picked = { country: from.country, rating };
        const change = changing(systems, picked);
        const within = theirs.map((r) => r.age).filter((a) => a <= age);
        // None in Portugal for a limit below its youngest (decision 102 in #492).
        const oldest = within.length ? Math.max(...within) : null;
        const to = change("toCountry", country);
        expect(ageIn(to), `${from.country} ${rating} in ${country}`).toBe(oldest);
        expect(to.rating === "").toBe(oldest === null);
        // On to the third country, no older than what it now is, and home.
        const third = systems.find((s) => s !== from && s.country !== country)!;
        expect(ageIn(change("toCountry", third.country)) ?? 0).toBeLessThanOrEqual(oldest ?? age);
        expect(change("toCountry", from.country)).toEqual(picked);
      }
});

test("a country's rating is had back until one is picked, within the main profile's, and never one not known (#491)", () => {
  const from = (country: string, rating: string, most?: number) => {
    const change = changing(ratings.items, { country, rating }, most);
    return (how: "toCountry" | "toRating", value: string) => change(how, value).rating;
  };
  // R gave 15; 15 then picked for itself is 15, not R.
  const r = from("US", "R");
  expect([r("toCountry", "GB"), r("toRating", "12A"), r("toRating", "15"), r("toCountry", "US")]).toEqual([
    "15",
    "12A",
    "15",
    "PG-13",
  ]);
  // Set wider by an administrator than its main profile's 12: never past it, going back too.
  const wide = from("US", "R", 12);
  expect([wide("toCountry", "GB"), wide("toCountry", "US")]).toEqual(["12A", "PG"]);
  // Held to all ages while Bosh doesn't know it, so it goes to the youngest.
  const gone = from("GB", "X");
  expect([gone("toCountry", "US"), gone("toCountry", "GB")]).toEqual(["G", "U"]);
});

test("a profile's limit saves the same rating again when its country is changed back (#491)", async () => {
  const sent = signedIn(limitsServer(KIDS, { age: { how: "rating", country: "US", rating: "PG-13" } }).routes);
  start(kidsPage);
  await userEvent.selectOptions(await screen.findByLabelText("Ratings of"), "GB");
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "GB", rating: "12A" }));
  await screen.findByText("Kids is held to age 12.");
  await userEvent.selectOptions(screen.getByLabelText("Ratings of"), "US");
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "US", rating: "PG-13" }));
});

test("with no rating within a profile's age, none is chosen and nothing is saved until one is (#491)", async () => {
  const sent = signedIn(
    {
      ...limitsServer(KIDS, { age: { how: "age", age: 2 } }).routes,
      "GET /api/v1/limits/ratings": () => ({ status: 200, body: { items: [...ratings.items, portugal] } }),
    },
    { ...owner, server: { country: "PT" } },
  );
  start(kidsPage);
  const how = await screen.findByRole("group", { name: "Set it by" });
  const rating = () => screen.getByLabelText<HTMLSelectElement>("Up to");
  // By how it's set: Portugal's youngest is M/3.
  await userEvent.click(within(how).getByLabelText("A rating"));
  expect([rating().value, rating().selectedOptions[0]?.textContent]).toEqual(["", "Choose…"]);
  expect(screen.getByText("Kids is held to age 2.")).toBeTruthy();
  await userEvent.click(within(how).getByLabelText("An age"));
  expect(screen.getByLabelText<HTMLInputElement>("Age").value).toBe("2");
  expect(puts(sent)).toEqual([]);
  // By its country, back from it, and to it again.
  await userEvent.click(within(how).getByLabelText("A rating"));
  await userEvent.selectOptions(screen.getByLabelText("Ratings of"), "GB");
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "GB", rating: "U" }));
  await screen.findByText("Kids is held to age 0.");
  await userEvent.selectOptions(screen.getByLabelText("Ratings of"), "PT");
  expect(rating().value).toBe("");
  expect(screen.getByText("Kids is held to age 0.").parentElement?.textContent?.trim()).toBe("Kids is held to age 0.");
  await userEvent.selectOptions(screen.getByLabelText("Ratings of"), "GB");
  expect(rating().value).toBe("U");
  await userEvent.selectOptions(screen.getByLabelText("Ratings of"), "PT");
  expect(puts(sent)).toHaveLength(1);
  // Until one is picked.
  await userEvent.selectOptions(rating(), "M/3");
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "PT", rating: "M/3" }));
  expect(await screen.findByText("Kids is held to age 3.")).toBeTruthy();
  expect(within(rating()).queryByText("Choose…")).toBeNull();
});

test("a country with no rating within the main profile's age isn't offered, though it's the server's (#491)", async () => {
  const main = { profile: SIMON, name: "Simon", limits: { age: { how: "age", age: 2 } as const } };
  const sent = signedIn(
    {
      ...limitsServer(KIDS, {}, { within: main }).routes,
      "GET /api/v1/limits/ratings": () => ({ status: 200, body: { items: [...ratings.items, portugal] } }),
    },
    { ...owner, server: { country: "PT" } },
  );
  start(kidsPage);
  await userEvent.click(within(await screen.findByRole("group", { name: "Set it by" })).getByLabelText("A rating"));
  const country = screen.getByLabelText<HTMLSelectElement>("Ratings of");
  expect([...country.options].map((o) => o.value).sort()).toEqual(["GB", "US"]);
  expect(country.value).toBe("US");
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "US", rating: "G" }));
});

test("a country a limit is already in stays in the list, whatever the main profile's age (#491)", async () => {
  const main = { profile: SIMON, name: "Simon", limits: { age: { how: "age", age: 2 } as const } };
  signedIn({
    ...limitsServer(KIDS, { age: { how: "rating", country: "PT", rating: "M/3" } }, { within: main }).routes,
    "GET /api/v1/limits/ratings": () => ({ status: 200, body: { items: [...ratings.items, portugal] } }),
  });
  start(kidsPage);
  expect((await screen.findByLabelText<HTMLSelectElement>("Ratings of")).value).toBe("PT");
});

test("a rating spelled another way is the table's, as the server compares them (#491)", async () => {
  expect(["pg13", "Rated PG-13", " PG 13 ", "p.g/13"].map((r) => ratingAge(ratings.items, "US", r))).toEqual([
    13, 13, 13, 13,
  ]);
  expect(ratingAge(ratings.items, "US", "PG-14")).toBeNull();
  signedIn(limitsServer(KIDS, { age: { how: "rating", country: "US", rating: "pg13" } }).routes);
  start(kidsPage);
  expect(await screen.findByText("Kids is held to age 13.")).toBeTruthy();
  expect(screen.getByLabelText<HTMLSelectElement>("Up to").value).toBe("PG-13");
});

test("an age's readout names no rating where a country's youngest is past it (#491)", async () => {
  const held = async (age: number) => {
    const routes = {
      ...limitsServer(KIDS, { age: { how: "age", age } }).routes,
      "GET /api/v1/limits/ratings": () => ({ status: 200, body: { items: [...ratings.items, portugal] } }),
    };
    signedIn(routes, { ...owner, server: { country: "PT" } });
    start(kidsPage);
    const said = (await screen.findByText(`Kids is held to age ${age}.`)).parentElement?.textContent;
    cleanup();
    return said?.trim();
  };
  expect(await held(0)).toBe("Kids is held to age 0.");
  expect(await held(3)).toBe("Kids is held to age 3. About M/3 in Portugal.");
});

test("a birthday's age goes up as its month begins in the server's time zone, as the server says it (#223)", async () => {
  // Still February in the browser (and in UTC); March already where the server is.
  vi.setSystemTime(new Date("2027-02-28T10:00:00Z"));
  signedIn(
    limitsServer(KIDS, { age: { how: "birthday", month: 3, year: 2017 } }, { month: { year: 2027, month: 3 } }).routes,
  );
  start(kidsPage);
  expect(await screen.findByText("Kids is held to age 10.")).toBeTruthy();
  expect(screen.getByText("11 on March 1, 2028, and the limit ends at 21.")).toBeTruthy();
});

test("an age's readout names the country as What Kids sees does (#491)", async () => {
  const server = limitsServer(KIDS, { age: { how: "age", age: 9 } });
  signedIn(server.routes, { ...owner, server: { country: "GB" } });
  start(kidsPage);
  expect(await screen.findByText(/About PG in the UK\./)).toBeTruthy();
  const panel = await screen.findByRole("complementary", { name: "Kids' limits, in short" });
  expect(await within(panel).findByText(/\(PG in the UK\)/)).toBeTruthy();
});

test("a country is named in the server's words, or by its code where it has none", () => {
  expect(countryInWords("GB")).toBe("the UK");
  expect(countryInWords("us")).toBe("the US");
  expect(countryInWords("NL")).toBe("the Netherlands");
  expect(countryInWords("DE")).toBe("Germany");
  expect(countryInWords("XX")).toBe("XX");
});

test("the labels' summary leaves idle labels out", () => {
  expect(labelsLine({ hidden: [], shown: [], show: "as_well" }, true)).toBeNull();
  expect(labelsLine({ hidden: ["Scary"], shown: ["Family Night"], show: "as_well" }, true)).toBe(
    "Hides 1 label · Shows 1 past the age limit",
  );
  // No age limit: shown "as well" labels do nothing.
  expect(labelsLine({ hidden: ["Scary"], shown: ["Family Night"], show: "as_well" }, false)).toBe("Hides 1 label");
  expect(labelsLine({ hidden: [], shown: ["Christmas", "Family Night"], show: "instead" }, false)).toBe(
    "Only works labeled “Christmas” or “Family Night”",
  );
  // The main profile's hidden labels count too.
  expect(labelsLine({ hidden: ["Scary"], shown: [], show: "as_well" }, false, ["Scary", "Too sad"])).toBe(
    "Hides 2 labels",
  );
});

test("each age kind saves on its own, and the readout says the age", async () => {
  const server = limitsServer(KIDS);
  const sent = signedIn(server.routes);
  start(kidsPage);
  const how = await screen.findByRole("group", { name: "Set it by" });
  await userEvent.click(within(how).getByLabelText("A rating"));
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "US", rating: "PG" }));
  expect(await screen.findByText("Kids is held to age 10.")).toBeTruthy();
  await userEvent.selectOptions(screen.getByLabelText("Ratings of"), "GB");
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "GB", rating: "PG" }));
  await userEvent.selectOptions(screen.getByLabelText("Up to"), "12A");
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "GB", rating: "12A" }));
  await userEvent.click(within(how).getByLabelText("An age"));
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "age", age: 12 }));
  await userEvent.click(screen.getByRole("button", { name: "Fewer: Age" }));
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "age", age: 11 }));
  await userEvent.click(within(how).getByLabelText("A birthday"));
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "birthday", month: 11, year: 2015 }));
  await userEvent.selectOptions(screen.getByLabelText("Month"), "3");
  await userEvent.selectOptions(screen.getByLabelText("Year"), "2017");
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "birthday", month: 3, year: 2017 }));
  expect(await screen.findByText("Kids is held to age 9.")).toBeTruthy();
  expect(screen.getByText("10 on March 1, 2027, and the limit ends at 21.")).toBeTruthy();
  // The readout says it all: no line under the choice but a rating's.
  expect(screen.queryByText(/goes up a year/)).toBeNull();
  expect(screen.queryByText(/comes down to an age/)).toBeNull();
  // Unrated works, once there's an age limit.
  await userEvent.click(screen.getByRole("switch", { name: "Show unrated works" }));
  await waitFor(() => expect(puts(sent).at(-1)?.unrated).toBe(true));
  await userEvent.click(within(how).getByLabelText("No limit"));
  await waitFor(() => expect(puts(sent).at(-1)?.age).toBeNull());
  expect(screen.queryByRole("switch", { name: "Show unrated works" })).toBeNull();
  expect(screen.getAllByText("Saved").length).toBeGreaterThan(0);
});

test("labels: collapsed while none are set; with an age limit, also show as well as or instead of the rest", async () => {
  const server = limitsServer(KIDS, { age: { how: "age", age: 9 } });
  const sent = signedIn(server.routes);
  start(kidsPage);
  const toggle = await screen.findByRole("button", { name: "Add labels" });
  expect(toggle.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("combobox", { name: "Add a label to hide" })).toBeNull();
  await userEvent.click(toggle);
  expect(toggle.getAttribute("aria-expanded")).toBe("true");
  expect(toggle.textContent).toBe("Done");
  expect(document.activeElement).toBe(toggle);
  await userEvent.selectOptions(screen.getByLabelText("Add a label to hide"), "Scary");
  await waitFor(() => expect(puts(sent).at(-1)?.hidden).toEqual(["Scary"]));
  expect(screen.getByRole("heading", { name: "Also show works with these labels" })).toBeTruthy();
  await userEvent.selectOptions(screen.getByLabelText("Add a label to show"), "Family Night");
  await waitFor(() => expect(puts(sent).at(-1)).toMatchObject({ shown: ["Family Night"], show: "as_well" }));
  expect(await screen.findByText("Hides 1 label · Shows 1 past the age limit")).toBeTruthy();
  expect(screen.getByText("If a work has labels in both lists, it stays hidden.")).toBeTruthy();
  await userEvent.click(screen.getByLabelText(/Instead of the rest/));
  await waitFor(() => expect(puts(sent).at(-1)?.show).toBe("instead"));
  await userEvent.click(screen.getByRole("button", { name: "Stop hiding Scary" }));
  await waitFor(() => expect(puts(sent).at(-1)?.hidden).toEqual([]));
  // One line says whose tags they are; the lists' headings say what they do.
  expect(screen.getByText("Your own tags on works, added on a work's page.")).toBeTruthy();
  expect(screen.queryByText(/whatever their rating/)).toBeNull();
});

test("a long label: whole in its chip and its button's name, cut in the sentences", async () => {
  const long = "Not for anyone under sixteen, whatever the rating on the box says";
  const server = limitsServer(KIDS, { hidden: ["Scary", long], shown: [long + "!"], show: "instead" });
  signedIn({
    ...server.routes,
    [`GET /api/v1/profiles/${KIDS}/sees/check`]: () => ({
      status: 200,
      body: {
        items: [
          {
            id: "w1",
            title: "Tenet",
            year: 2020,
            sees: false,
            reasons: [{ against: true, text: `It's labeled ${long.toUpperCase()}, which Kids never sees.` }],
          },
        ],
      },
    }),
  });
  start(kidsPage);
  const remove = await screen.findByRole("button", { name: `Stop hiding ${long}` });
  expect(remove.closest("li")!.querySelector("bdi")!.textContent).toBe(long);
  const cut = "Not for anyone under sixteen, whatever…";
  // The summary row and What Kids sees.
  await waitFor(() => expect(screen.getAllByText(cut)).toHaveLength(2));
  for (const short of screen.getAllByText(cut)) expect(short.getAttribute("aria-hidden")).toBe("true");
  expect(screen.getByRole("link", { name: new RegExp(`^Never anything labeled Scary, ${long}\\.`) })).toBeTruthy();
  // Why a title is hidden, the label as the work has it.
  await userEvent.type(screen.getByRole("searchbox", { name: "Check a title" }), "Tenet");
  await userEvent.click(await screen.findByRole("button", { name: /^Tenet/ }));
  expect(screen.getByText(long.toUpperCase()).className).toBe("sr-only");
});

test("labels without an age limit only show, and leftovers from a removed one are idle", async () => {
  const server = limitsServer(KIDS, { shown: ["Christmas"], show: "as_well" });
  const sent = signedIn(server.routes);
  start(kidsPage);
  // Open, since a label is set.
  expect(await screen.findByRole("heading", { name: "Only show works with these labels" })).toBeTruthy();
  expect(screen.getByText(/they change nothing until one is set/)).toBeTruthy();
  expect(screen.getByText("None", { selector: "span" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Show only these works instead" }));
  await waitFor(() => expect(puts(sent).at(-1)?.show).toBe("instead"));
  expect(await screen.findByText("Only works labeled “Christmas”")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Stop showing Christmas" }));
  await waitFor(() => expect(puts(sent).at(-1)).toMatchObject({ shown: [], show: "as_well" }));
  // The first label shown with no age limit: only these.
  await userEvent.selectOptions(screen.getByLabelText("Add a label to show"), "Family Night");
  await waitFor(() => expect(puts(sent).at(-1)).toMatchObject({ shown: ["Family Night"], show: "instead" }));
});

test("a main profile's own limits are as far as its other profiles go: past them is grayed out", async () => {
  const server = limitsServer(
    MILA,
    { libraries: [kidsMovies.id], age: { how: "age", age: 8 }, streams: 1 },
    {
      within: {
        profile: PRIYA,
        name: "Priya",
        limits: {
          libraries: [kidsMovies.id, "l3"],
          age: { how: "rating", country: "GB", rating: "12A" },
          hidden: ["Scary"],
          streams: 2,
          conversion: false,
        },
      },
    },
  );
  const mila = profile(MILA, PRIYA_A, "Mila");
  const sent = signedIn(
    {
      ...server.routes,
      [`GET /api/v1/profiles/${MILA}`]: () => ({ status: 200, body: mila }),
      "GET /api/v1/account": () => ({
        status: 200,
        body: { ...simonA, id: PRIYA_A, profiles: [profile(PRIYA, PRIYA_A, "Priya", { main: true }), mila] },
      }),
    },
    priyaMe,
    [movies, kidsMovies],
  );
  start(`/account/profiles/${MILA}`);
  expect(await screen.findByText("Priya's own limits are as far as Mila can go.")).toBeTruthy();
  expect(screen.getByText("Saving also brings Mila within your account's limits.")).toBeTruthy();
  // Libraries past hers, and Every library, are grayed out, not hidden.
  expect((screen.getByLabelText(/Every library/) as HTMLInputElement).disabled).toBe(true);
  expect((screen.getByRole("checkbox", { name: /Not one of Priya's libraries/ }) as HTMLInputElement).disabled).toBe(
    true,
  );
  // No age limit isn't hers to give; ratings above hers are grayed.
  const how = screen.getByRole("group", { name: "Set it by" });
  expect((within(how).getByLabelText("No limit") as HTMLInputElement).disabled).toBe(true);
  expect(screen.getByLabelText("Age").getAttribute("max")).toBe("12");
  await userEvent.click(within(how).getByLabelText("A rating"));
  const rating = await screen.findByLabelText("Up to");
  const restricted = within(rating).getByRole("option", { name: /^R:/ }) as HTMLOptionElement;
  expect(restricted.disabled).toBe(true);
  expect(restricted.textContent).toContain("(above Priya)");
  // Her hidden labels hide here too, locked.
  expect(screen.getByText("Scary")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Stop hiding Scary" })).toBeNull();
  // The main profile's wording: the administrators' tags.
  expect(screen.getByText("Tags your server's administrators put on works.")).toBeTruthy();
  // Can do heads with the same notice. Playing: no more streams than hers; conversion off as hers is.
  await userEvent.click(screen.getByRole("link", { name: "Can do" }));
  expect(await screen.findByText("Priya's own limits are as far as Mila can go.")).toBeTruthy();
  expect(await screen.findByText("At most 2, as Priya.")).toBeTruthy();
  const conversion = screen.getByRole("switch", { name: "Convert video when a device needs it" }) as HTMLButtonElement;
  expect(conversion.disabled).toBe(true);
  expect(screen.getAllByText("Off for Priya, so off here too.").length).toBeGreaterThan(0);
  // What it saves stays within hers, wider values left from an administrator narrowed with it.
  await waitFor(() => expect(puts(sent, MILA).length).toBeGreaterThan(0));
  expect(puts(sent, MILA)[0]).toMatchObject({ libraries: [kidsMovies.id], conversion: false, streams: 1 });
});

test("a refused change says why beside its part, and goes back to what's saved", async () => {
  const server = limitsServer(
    KIDS,
    {},
    { refuse: (body) => (body.streams > 5 ? { field: "streams", message: "At most 5 here." } : null) },
  );
  const sent = signedIn(server.routes);
  start(`${kidsPage}/can-do`);
  const streams = await screen.findByLabelText("Streams at once");
  await userEvent.clear(streams);
  await userEvent.type(streams, "9");
  await userEvent.tab();
  expect(await screen.findByText("At most 5 here.")).toBeTruthy();
  await waitFor(() => expect((screen.getByLabelText("Streams at once") as HTMLInputElement).value).toBe("3"));
  // The next change carries only itself, not the refused one.
  await userEvent.click(screen.getByRole("switch", { name: "Add subtitles to copies" }));
  await waitFor(() => expect(puts(sent).at(-1)).toMatchObject({ subtitles: false, streams: 3 }));
});

test("What Kids sees: the count, the limits in two groups leading to where each is changed, and Check a title", async () => {
  vi.useRealTimers();
  const server = limitsServer(KIDS, { age: { how: "age", age: 9 } });
  signedIn(server.routes);
  start(kidsPage);
  const panel = await screen.findByRole("complementary", { name: "Kids' limits, in short" });
  expect(within(panel).getByRole("heading", { name: "What Kids sees" })).toBeTruthy();
  const guide = () => screen.getByRole("link", { name: /^Guide / }).getAttribute("href");
  expect(guide()).toBe("https://bosh.media/docs/managing-your-household/viewing-limits/");
  expect(await within(panel).findByText("96")).toBeTruthy();
  expect(within(panel).getByText("of 1,570 works")).toBeTruthy();
  const age = await within(panel).findByRole("link", { name: /^Works rated for age 9 and under \(PG in the UK\)\./ });
  expect(age.textContent).toContain("Change it in Age limit");
  // On its own tab, a line goes to its section, which takes focus.
  await userEvent.click(age);
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Age limit"));
  // What Kids can do: its lines lead to the Can do tab, and their section.
  const can = within(panel).getByRole("group", { name: "What Kids can do" });
  await userEvent.click(within(can).getByRole("link", { name: /^Downloads on any device\./ }));
  expect(await screen.findByRole("heading", { name: "Playing" })).toBeTruthy();
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Downloads"));
  expect(screen.getByRole("link", { name: "Can do" }).getAttribute("aria-current")).toBe("page");
  expect(guide()).toBe("https://bosh.media/docs/managing-your-household/download-permissions/");
  // The panel stays beside every tab, and Check a title with it.
  const still = screen.getByRole("complementary", { name: "Kids' limits, in short" });
  await userEvent.type(within(still).getByRole("searchbox", { name: "Check a title" }), "Tenet");
  await userEvent.click(await within(still).findByRole("button", { name: /Tenet/ }));
  expect(await within(still).findByText("Hidden from Kids")).toBeTruthy();
  expect(within(still).getByText("It's rated 12A, for 12 and over, above Kids' 9.")).toBeTruthy();
});

test("a child's profile never asks for labels, limits or what anyone sees", async () => {
  const sent = signedIn({}, milaMe);
  start(`/account/profiles/${PRIYA}`);
  await waitFor(() => expect(sent.some((s) => s.route === "GET /api/v1/me")).toBe(true));
  start("/settings/users");
  await screen.findAllByText(/Settings/);
  const asked = sent.map((s) => s.route);
  expect(
    asked.some((r) => r.includes("/limits") || r.includes("/labels") || r.includes("/sees") || r.includes("/accounts")),
  ).toBe(false);
});

test("an administrator's profile has no limits to set", async () => {
  signedIn(limitsServer(KIDS, {}, { role: "administrator" }).routes);
  start(kidsPage);
  expect(
    await screen.findByText(/Kids is an administrator: administrators see every library and every rating/),
  ).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "Libraries" })).toBeNull();
});

test("What … sees shows the age line as the server words it, dates and all (#200)", async () => {
  vi.useRealTimers();
  const server = limitsServer(KIDS, { age: { how: "birthday", month: 4, year: 2017 } });
  const said =
    "Works rated for age 9 and under (PG in the UK). Goes up with Kids' birthday: 10 on April 1, 2027, and the limit ends at 21.";
  signedIn({
    ...server.routes,
    [`GET /api/v1/profiles/${KIDS}/sees`]: () => ({
      status: 200,
      body: { profile: KIDS, name: "Kids", works: 96, of: 1570, lines: [{ kind: "age", text: said }] },
    }),
  });
  start(kidsPage);
  const panel = await screen.findByRole("complementary", { name: "Kids' limits, in short" });
  expect(await within(panel).findByText(said)).toBeTruthy();
});

test("each library says how many works it has, as its kind counts them (#220)", async () => {
  const server = limitsServer(KIDS);
  signedIn(server.routes, owner, [
    { ...movies, works: 214 },
    { ...kidsMovies, works: 1 },
    { id: "l3", name: "TV", kind: "shows", hidden: false, works: 1200 },
    { id: "l4", name: "Home videos", kind: "videos", hidden: false },
  ]);
  start(kidsPage);
  expect(await screen.findByText("214 movies")).toBeTruthy();
  expect(screen.getByText("1 movie")).toBeTruthy();
  expect(screen.getByText("1,200 shows")).toBeTruthy();
  // Left out when the server couldn't count them.
  const videos = screen.getByText("Home videos", { selector: "main span" }).parentElement!;
  expect(videos.querySelector("small")).toBeNull();
});

test("a rating's choices say what each means, and a new one starts in the server's country (#222, #200)", async () => {
  const server = limitsServer(KIDS);
  const meant = {
    items: ratings.items.map((system) => ({
      ...system,
      ratings: system.ratings.map((r) => ({
        ...r,
        meaning: r.age === 0 ? "Suitable for all" : `Suitable for ${r.age} and over`,
      })),
    })),
  };
  const sent = signedIn(
    { ...server.routes, "GET /api/v1/limits/ratings": () => ({ status: 200, body: meant }) },
    { ...owner, server: { country: "GB" } },
  );
  start(kidsPage);
  const how = await screen.findByRole("group", { name: "Set it by" });
  await userEvent.click(within(how).getByLabelText("A rating"));
  // The server's country, not the browser's (the US).
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "GB", rating: "12A" }));
  const options = within(screen.getByLabelText("Up to"))
    .getAllByRole("option")
    .map((o) => o.textContent);
  expect(options).toEqual([
    "U: Suitable for all",
    "PG: Suitable for 8 and over",
    "12A: Suitable for 12 and over",
    "15: Suitable for 15 and over",
    "18: Suitable for 18 and over",
  ]);
});

test("without the server's country, a rating starts in the browser's", async () => {
  const server = limitsServer(KIDS);
  const sent = signedIn(server.routes, { ...owner, server: {} });
  start(kidsPage);
  await userEvent.click(within(await screen.findByRole("group", { name: "Set it by" })).getByLabelText("A rating"));
  await waitFor(() => expect(puts(sent).at(-1)?.age).toEqual({ how: "rating", country: "US", rating: "PG" }));
  // No meaning given: the age it's for.
  expect(within(screen.getByLabelText("Up to")).getAllByRole("option")[0]?.textContent).toBe("G: all ages");
});

test("a library's count follows its works as they change", async () => {
  const stream = events();
  let works = 214;
  const server = limitsServer(KIDS);
  signedIn({
    ...server.routes,
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [{ ...movies, works }, kidsMovies] } }),
  });
  start(kidsPage);
  expect(await screen.findByText("214 movies")).toBeTruthy();
  works = 244;
  stream.send("works_changed", { libraries: ["l1"] });
  expect(await screen.findByText("244 movies")).toBeTruthy();
});

const SEEN = new Date("2026-11-24T12:00:00Z").getTime();
const devices = [
  { id: "d1", name: "iPhone · Bosh app", kind: "browser" as const, seen: SEEN },
  { id: "d2", name: "iPad · Bosh app", kind: "browser" as const, seen: SEEN },
  { id: "d3", name: "Swiftfin · iPad", kind: "app" as const, seen: SEEN },
];

test("Downloads in a profile's limits: off, any device or only these, and the switches held where they can't be", async () => {
  const server = limitsServer(KIDS, {}, { devices, within: { profile: SIMON, name: "Simon", limits: {} } });
  const sent = signedIn(server.routes);
  start(`${kidsPage}/can-do`);
  const part = await screen.findByRole("region", { name: "Downloads" });
  expect(within(part).getByLabelText("Any device")).toHaveProperty("checked", true);
  // Off: neither sending nor managing can be on, and each says why.
  await userEvent.click(within(part).getByLabelText("Off"));
  await waitFor(() => expect(puts(sent).at(-1)).toMatchObject({ downloads: false }));
  const send = await within(part).findByRole("switch", { name: /Start downloads from another device/ });
  expect(send).toHaveProperty("disabled", true);
  expect(within(part).getAllByText("Needs downloading on at least one device.")).toHaveLength(2);
  // Only these: every device chosen to begin with, the apps under their own heading.
  await userEvent.click(within(part).getByLabelText(/^Only these devices/));
  await waitFor(() =>
    expect(puts(sent).at(-1)).toMatchObject({ downloads: true, download_devices: ["d1", "d2", "d3"] }),
  );
  expect(await within(part).findByText("Apps")).toBeTruthy();
  await userEvent.click(within(part).getByRole("checkbox", { name: /iPhone · Bosh app/ }));
  await userEvent.click(within(part).getByRole("checkbox", { name: /iPad · Bosh app/ }));
  await waitFor(() => expect(puts(sent).at(-1)).toMatchObject({ download_devices: ["d3"] }));
  // Only a Jellyfin app left: no downloads in Bosh.
  expect(await within(part).findByText("Only Jellyfin apps: no downloads in Bosh.")).toBeTruthy();
});

test("a profile under an age limit can't manage downloads, and chooses how long they play offline, never past its main profile's", async () => {
  const server = limitsServer(
    KIDS,
    { age: { how: "age", age: 9 }, offline_days: 3 },
    { devices, within: { profile: SIMON, name: "Simon", limits: { offline_days: 7 } } },
  );
  const sent = signedIn(server.routes);
  start(`${kidsPage}/can-do`);
  const part = await screen.findByRole("region", { name: "Downloads" });
  expect(within(part).getByRole("switch", { name: /Manage everyone’s downloads/ })).toHaveProperty("disabled", true);
  expect(within(part).getByText("Not with viewing limits.")).toBeTruthy();
  const offline = within(part).getByLabelText("Play offline for");
  // Simon's play for 7 days at most, so "as long as they're kept" isn't Kids' to give.
  expect([...offline.querySelectorAll("option")].map((o) => o.textContent)).toEqual(["1 day", "3 days", "7 days"]);
  await userEvent.selectOptions(offline, "7");
  await waitFor(() => expect(puts(sent).at(-1)).toMatchObject({ offline_days: 7 }));
});

/** A phone's width, as the page asks for it. */
function onPhone() {
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query.includes("max-width: 899px") || query.includes("max-width: 680px"),
    media: query,
    addEventListener: () => {},
    removeEventListener: () => {},
  }));
}

test("on a phone the panel is on Sees only, closed to its count, and a line closes it on its way", async () => {
  vi.useRealTimers();
  onPhone();
  signedIn(limitsServer(KIDS, { age: { how: "age", age: 9 } }).routes);
  start(kidsPage);
  const panel = await screen.findByRole("complementary", { name: "Kids' limits, in short" });
  expect(await within(panel).findByText("96")).toBeTruthy();
  // Closed: the count and the bar, and More.
  const more = within(panel).getByRole("button", { name: "More" });
  expect(more.getAttribute("aria-expanded")).toBe("false");
  expect(within(panel).queryByRole("link")).toBeNull();
  expect(within(panel).queryByRole("searchbox")).toBeNull();
  await userEvent.click(more);
  expect(more.getAttribute("aria-expanded")).toBe("true");
  expect(more.textContent).toBe("Less");
  expect(within(panel).getByRole("searchbox", { name: "Check a title" })).toBeTruthy();
  // A line to Can do: the panel isn't there, and the section takes focus.
  await userEvent.click(within(panel).getByRole("link", { name: /^Downloads on any device\./ }));
  await waitFor(() => expect(document.activeElement?.textContent).toBe("Downloads"));
  expect(screen.queryByRole("complementary", { name: "Kids' limits, in short" })).toBeNull();
  // Back on Sees, it's closed again.
  await userEvent.click(screen.getByRole("link", { name: "Sees" }));
  const again = await screen.findByRole("complementary", { name: "Kids' limits, in short" });
  expect(within(again).getByRole("button", { name: "More" }).getAttribute("aria-expanded")).toBe("false");
});

test("a TV keeps the panel beside every tab, whatever its width", async () => {
  onPhone();
  turnOnTv();
  try {
    signedIn(limitsServer(KIDS).routes);
    start(`${kidsPage}/can-do`);
    const panel = await screen.findByRole("complementary", { name: "Kids' limits, in short" });
    expect(within(panel).queryByRole("button", { name: "More" })).toBeNull();
    expect(await screen.findByRole("heading", { name: "Playing" })).toBeTruthy();
  } finally {
    stopTv();
    sessionStorage.clear();
  }
});

test("the main profile's lines sit in their groups: what it sees with Sees, what it can do with Can do", async () => {
  const server = limitsServer(KIDS, {}, { within: { profile: SIMON, name: "Simon", limits: {} } });
  signedIn({
    ...server.routes,
    [`GET /api/v1/profiles/${KIDS}/sees`]: () => ({
      status: 200,
      body: {
        profile: KIDS,
        name: "Kids",
        works: 96,
        of: 1570,
        lines: [{ kind: "age", text: "Every age rating." }],
        within: {
          name: "Simon",
          lines: [
            { kind: "age", text: "Works rated up to 15 in the UK." },
            { kind: "playing", text: "Only copies that play as they are." },
          ],
        },
      },
    }),
  });
  start(kidsPage);
  const panel = await screen.findByRole("complementary", { name: "Kids' limits, in short" });
  const group = await within(panel).findByRole("group", { name: "What Kids can do" });
  const playing = within(group).getByText("Only copies that play as they are.");
  expect(within(group).queryByText("Works rated up to 15 in the UK.")).toBeNull();
  expect(within(panel).getByText("Works rated up to 15 in the UK.")).toBeTruthy();
  // Not changed here: plain, not links.
  expect(within(panel).queryByRole("link", { name: /Only copies/ })).toBeNull();
  // Playing has a play icon, never the TV that stands for shows.
  expect(playing.closest("li")?.querySelector("path")?.getAttribute("d")).toMatch(/^M8 5\.5v13/);
});

test("only an administrator lets a profile request, once a library takes requests", async () => {
  const server = limitsServer(KIDS, {});
  const takes = {
    may: true,
    not_here: "on",
    libraries: [{ library: "l1", name: "Movies", kind: "movies", connection: "Radarr", reachable: true }],
  };
  const sent = signedIn({ ...server.routes, "GET /api/v1/requests/options": () => ({ status: 200, body: takes }) });
  start(`${kidsPage}/can-do`);
  const part = await screen.findByRole("region", { name: "Requests" });
  const may = within(part).getByRole("switch", { name: /Request films and shows/ });
  expect(may.getAttribute("aria-checked")).toBe("false");
  // What it can do says so too, and leads to the switch.
  const can = await screen.findByRole("group", { name: "What Kids can do" });
  expect(within(can).getByRole("link", { name: /^No requests\./ })).toBeTruthy();
  await userEvent.click(may);
  await waitFor(() => expect(puts(sent).at(-1)).toMatchObject({ wanting: true }));
  expect(await within(can).findByRole("link", { name: /^Requests films and shows\./ })).toBeTruthy();
});

test("with no library taking requests, there's nothing to let a profile request", async () => {
  const server = limitsServer(KIDS, {});
  const none = { may: true, not_here: "off", libraries: [] };
  signedIn({ ...server.routes, "GET /api/v1/requests/options": () => ({ status: 200, body: none }) });
  start(`${kidsPage}/can-do`);
  await screen.findByRole("region", { name: "Downloads" });
  expect(screen.queryByRole("region", { name: "Requests" })).toBeNull();
  expect(screen.queryByText("No requests.")).toBeNull();
});
