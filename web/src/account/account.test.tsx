import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import { i18n, setLanguage, shipForTests } from "../i18n";
import { describedAs, focused, goElsewhere, held, press, refused, type, wrongPassword } from "../forms/testing";
import { forgetShellShown } from "../shell/Shell";
import { at, framesAtOnce, lineBefore, noConnection, serve, settled, start, UNREACHABLE, type Route } from "../testing";
import { limitsServer } from "../limits/testing";
import { browserOf } from "./data";
import { emailLanding } from "./emailLink";
import { deviceId } from "../profile";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.account();

const ACCOUNT = "a0000000-0000-4000-8000-000000000001";
const SIMON = "p0000000-0000-4000-8000-000000000001";
const KIDS = "p0000000-0000-4000-8000-000000000002";
const PRIYA = "p0000000-0000-4000-8000-000000000003";

const profile = (id: string, name: string, more: Record<string, unknown> = {}) => ({
  id,
  account: ACCOUNT,
  name,
  role: "member",
  main: false,
  has_pin: false,
  subtitles: "foreign",
  language: null,
  audio_language: null,
  subtitle_language: null,
  picture: null,
  created: "2026-10-02T09:12:00Z",
  ...more,
});

const simon = profile(SIMON, "Simon", { role: "owner", main: true });
const kids = profile(KIDS, "Kids", { has_pin: true });

const mainMe = {
  account: { id: ACCOUNT, name: "simon", password_change_needed: false },
  profile: { id: SIMON, name: "Simon", role: "owner", main: true },
};
const kidsMe = {
  account: { id: ACCOUNT, name: "simon", password_change_needed: false },
  profile: { id: KIDS, name: "Kids", role: "member", main: false },
};

const movies = { id: "l1", name: "Movies", kind: "movies", hidden: false };
const shows = { id: "l2", name: "Shows", kind: "shows", hidden: false };

const now = new Date();
const sessions = [
  {
    id: "s1",
    profile: { id: SIMON, name: "Simon" },
    user_agent:
      "Mozilla/5.0 (Macintosh; Intel Mac OS X 14_5) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36",
    address: "192.168.1.34",
    created: "2026-10-02T09:12:00Z",
    last_used: now.toISOString(),
    current: true,
  },
  {
    id: "s2",
    profile: { id: KIDS, name: "Kids" },
    user_agent:
      "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1",
    address: "203.0.113.42",
    place: {
      kind: "country",
      country: "PT",
      places_by: { text: "IP Geolocation by DB-IP", link: "https://db-ip.com" },
    },
    created: "2026-10-04T18:30:00Z",
    last_used: "2026-11-02T07:55:00Z",
    current: false,
  },
];

/** Signed in as `who`, with the shell's routes and Account's, and `more`. */
function signedIn(more: Record<string, Route> = {}, who: unknown = mainMe) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: who }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies, shows] } }),
    "GET /api/v1/account": () => ({
      status: 200,
      body: {
        id: ACCOUNT,
        name: "simon",
        home: true,
        password_change_needed: false,
        two_step: false,
        two_step_required: false,
        created: "2026-10-02T09:12:00Z",
        profiles: [simon, kids],
      },
    }),
    "GET /api/v1/account/profiles": () => ({
      status: 200,
      body: [
        { id: SIMON, name: "Simon", role: "owner", main: true, current: who === mainMe, pin_needed: false },
        { id: KIDS, name: "Kids", role: "member", main: false, current: who === kidsMe, pin_needed: true },
      ],
    }),
    [`GET /api/v1/profiles/${SIMON}`]: () => ({ status: 200, body: simon }),
    [`GET /api/v1/profiles/${KIDS}`]: () => ({ status: 200, body: kids }),
    "GET /api/v1/account/sessions": () => ({ status: 200, body: sessions }),
    "GET /api/v1/account/sign-in": () => ({ status: 200, body: { password: true, links: [] } }),
    ...more,
  });
}

const sentTo = (sent: { route: string; body: unknown }[], route: string) => sent.filter((s) => s.route === route);

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
  sessionStorage.clear();
  vi.useRealTimers();
});

test("the user menu's Account link opens Account, which opens on Profile", async () => {
  signedIn();
  start("/");
  await userEvent.click(await screen.findByRole("button", { name: "User menu for Simon" }));
  await userEvent.click(screen.getByRole("link", { name: "Account" }));
  await waitFor(() => expect(at.current).toBe("/account/profile"));
  expect(await screen.findByRole("heading", { level: 1, name: "Profile" })).toBeTruthy();
});

test("the main profile has every area", async () => {
  signedIn();
  start("/account/profile");
  const nav = await screen.findByRole("navigation", { name: "Account" });
  for (const name of [
    "Profile",
    "Appearance",
    "Profiles",
    "Sign-in",
    "Sessions",
    "Apps and devices",
    "Quick Connect",
    "Notifications",
  ])
    expect(within(nav).getByRole("link", { name })).toBeTruthy();
  expect(within(nav).queryByRole("link", { name: /Your data/ })).toBeNull();
  expect(within(nav).getByRole("link", { name: "Quick Connect" })).toBeTruthy();
  expect(within(nav).getByRole("link", { name: "Apps and devices" })).toBeTruthy();
});

test("a picture saved in Profile shows in the user menu at once", async () => {
  const address = `/api/v1/profiles/${SIMON}/picture?v=1`;
  let saved = false;
  signedIn({
    // Once saved, asking again fails: the menu has the new face from the save's answer.
    "GET /api/v1/me": () =>
      saved
        ? { status: 500, body: { code: "internal", message: "Something went wrong." } }
        : { status: 200, body: mainMe },
    [`PUT /api/v1/profiles/${SIMON}/picture`]: () => {
      saved = true;
      return { status: 200, body: { ...simon, picture: address } };
    },
  });
  const user = userEvent.setup();
  start("/account/profile");
  await screen.findByRole("button", { name: "Choose a picture…" });
  const menu = screen.getByRole("button", { name: /User menu/ });
  expect(menu.querySelector("img")).toBeNull();
  const input = document.querySelector<HTMLInputElement>('input[type="file"]')!;
  await user.upload(input, new File(["png"], "me.png", { type: "image/png" }));
  expect(await screen.findByText("Picture saved.")).toBeTruthy();
  await waitFor(() => expect(menu.querySelector("img")?.getAttribute("src")).toBe(address));
});

test("a profile that isn't the main one sees only its own pages, and who looks after the rest", async () => {
  const sent = signedIn({}, kidsMe);
  start("/account/profile");
  const nav = await screen.findByRole("navigation", { name: "Account" });
  expect(
    within(nav)
      .getAllByRole("link")
      .map((l) => l.textContent),
  ).toEqual(["Profile", "Appearance", "Quick Connect", "Notifications", "Apps and devices"]);
  expect(
    await within(nav).findByText(
      "Simon's profile looks after the account's sign-in and sessions, and every profile's apps.",
    ),
  ).toBeTruthy();
  // Its PIN says the main profile is never asked.
  expect(
    await screen.findByText(/Simon, the account's main profile, is never asked, and can change or remove it\./),
  ).toBeTruthy();
  expect(sent.some((s) => s.route === "GET /api/v1/account" || s.route === "GET /api/v1/account/sessions")).toBe(false);
});

test("an Account page a profile can't open answers Nothing here, with the way to its Profile", async () => {
  const sent = signedIn({}, kidsMe);
  start("/account/sessions");
  expect(await screen.findByRole("heading", { level: 1, name: "Nothing here" })).toBeTruthy();
  expect(sent.some((s) => s.route === "GET /api/v1/account/sessions")).toBe(false);
  await userEvent.click(screen.getByRole("link", { name: "Go to your Profile" }));
  expect(await screen.findByRole("heading", { level: 1, name: "Profile" })).toBeTruthy();
  // Another profile's page, by its address: the same.
  cleanup();
  forgetShellShown();
  start(`/account/profiles/${SIMON}`);
  expect(await screen.findByRole("heading", { level: 1, name: "Nothing here" })).toBeTruthy();
});

test("a child's profile never sees limits, labels or birthdays on its pages", async () => {
  signedIn({}, kidsMe);
  start("/account/profile");
  await screen.findByRole("heading", { level: 2, name: "Your libraries" });
  await within(screen.getByRole("main")).findByText("Movies");
  const main = screen.getByRole("main");
  expect(main.textContent).not.toMatch(/limit|label|birthday|age limit/i);
});

test("the name saves as it changes; emptied, the old one stays", async () => {
  let name = "Simon";
  const sent = signedIn({
    [`GET /api/v1/profiles/${SIMON}`]: () => ({ status: 200, body: { ...simon, name } }),
    [`PATCH /api/v1/profiles/${SIMON}`]: (body) => {
      name = (body as { name: string }).name;
      return { status: 200, body: { ...simon, name } };
    },
  });
  start("/account/profile");
  const field = await screen.findByLabelText("Name");
  await userEvent.clear(field);
  await userEvent.type(field, "Si");
  await userEvent.tab();
  await waitFor(() => expect(sentTo(sent, `PATCH /api/v1/profiles/${SIMON}`)).toHaveLength(1));
  expect(sentTo(sent, `PATCH /api/v1/profiles/${SIMON}`)[0]?.body).toEqual({ name: "Si" });
  expect(await screen.findByText("Saved")).toBeTruthy();
  expect(await screen.findByText("Name saved.")).toBeTruthy();

  await userEvent.clear(field);
  await userEvent.tab();
  expect((field as HTMLInputElement).value).toBe("Si");
  expect(sentTo(sent, `PATCH /api/v1/profiles/${SIMON}`)).toHaveLength(1);
});

test("a name the server refuses says why beside the field", async () => {
  signedIn({
    [`PATCH /api/v1/profiles/${SIMON}`]: () => ({
      status: 422,
      body: {
        code: "invalid",
        message: "Use 1 to 64 characters.",
        details: { fields: { name: "Use 1 to 64 characters." } },
      },
    }),
  });
  start("/account/profile");
  const field = await screen.findByLabelText("Name");
  await userEvent.type(field, "!");
  await userEvent.tab();
  expect(await screen.findByText("Use 1 to 64 characters.")).toBeTruthy();
  expect(field.getAttribute("aria-invalid")).toBe("true");
});

test("languages and subtitles save as they change", async () => {
  let now: Record<string, unknown> = simon;
  const sent = signedIn({
    [`GET /api/v1/profiles/${SIMON}`]: () => ({ status: 200, body: now }),
    [`PATCH /api/v1/profiles/${SIMON}`]: (body) => {
      now = { ...now, ...(body as object) };
      return { status: 200, body: now };
    },
  });
  start("/account/profile");
  // A new profile's audio is in its own language; a language set says what follows.
  const audio = (await screen.findByLabelText("Audio")) as HTMLSelectElement;
  expect(audio.selectedOptions[0]?.textContent).toBe("Your language");
  expect(screen.getByText("Else the file's own.")).toBeTruthy();
  await userEvent.selectOptions(audio, "fr");
  await waitFor(() =>
    expect(sentTo(sent, `PATCH /api/v1/profiles/${SIMON}`)[0]?.body).toEqual({ audio_language: "fr" }),
  );
  // The original language is kept as such, and says its fallback.
  await userEvent.selectOptions(audio, "The original language");
  await waitFor(() =>
    expect(sentTo(sent, `PATCH /api/v1/profiles/${SIMON}`)[1]?.body).toEqual({ audio_language: "original" }),
  );
  expect(await screen.findByText("Else your language, then the file's own.")).toBeTruthy();
  expect([...audio.options].filter((o) => o.value === "original")).toHaveLength(1);
  await userEvent.click(screen.getByRole("radio", { name: "Off" }));
  await waitFor(() => expect(sentTo(sent, `PATCH /api/v1/profiles/${SIMON}`)[2]?.body).toEqual({ subtitles: "off" }));
  // With subtitles off, there's no language to choose for them.
  await waitFor(() => expect(screen.queryByLabelText("Subtitle language")).toBeNull());
  await userEvent.selectOptions(screen.getByLabelText("Your language"), "");
  expect(sentTo(sent, `PATCH /api/v1/profiles/${SIMON}`)).toHaveLength(3);
});

test("your language names what it is, and audio's and subtitles' own follow it", async () => {
  let now: Record<string, unknown> = simon;
  signedIn(
    {
      [`GET /api/v1/profiles/${SIMON}`]: () => ({ status: 200, body: now }),
      [`PATCH /api/v1/profiles/${SIMON}`]: (body) => {
        now = { ...now, ...(body as object) };
        return { status: 200, body: now };
      },
    },
    { ...mainMe, server: { language: "en" } },
  );
  start("/account/profile");
  const own = (await screen.findByLabelText("Your language")) as HTMLSelectElement;
  expect(own.selectedOptions[0]?.textContent).toBe("The server's (English)");
  const audio = screen.getByLabelText("Audio") as HTMLSelectElement;
  const subtitles = screen.getByLabelText("Subtitle language") as HTMLSelectElement;
  expect(audio.options[0]?.textContent).toBe("Your language (English)");
  expect(subtitles.options[0]?.textContent).toBe("Your language (English)");
  // A line sets the leading choices apart from the languages.
  expect(lineBefore(own)).toBe(1);
  expect(lineBefore(audio)).toBe(2);
  expect(lineBefore(subtitles)).toBe(1);
  // In English, Bosh's own, nothing is said of it.
  expect(screen.queryByText("Bosh is shown in")).toBeNull();
  await userEvent.selectOptions(own, "de");
  await waitFor(() => expect(audio.options[0]?.textContent).toBe("Your language (Deutsch)"));
  expect(subtitles.options[0]?.textContent).toBe("Your language (Deutsch)");
  // Bosh ships English alone: there's nothing else to show it in, so it says which it's in.
  expect(screen.queryByLabelText("Show Bosh in")).toBeNull();
  const said = screen.getByRole("group", { name: "Bosh is shown in" });
  expect(within(said).getByText("English")).toBeTruthy();
  expect(within(said).getByText("Bosh isn't in German yet.")).toBeTruthy();
});

test("Bosh is shown in the language chosen for it where it isn't in the profile's own", async () => {
  // A second catalog, for the test alone.
  const unship = shipForTests("de");
  try {
    signedIn({}, { ...mainMe, profile: { ...mainMe.profile, language: "nl", interface_language: "de" } });
    start("/account/profile");
    await waitFor(() => expect(i18n.language).toBe("de"));
    expect(document.documentElement.lang).toBe("de");
  } finally {
    unship();
    await act(() => setLanguage("en"));
  }
});

test("while the server's language, which the profile follows, is unknown, the language shown stays", async () => {
  // A second catalog, for the test alone.
  const unship = shipForTests("de");
  try {
    signedIn({}, { ...mainMe, profile: { ...mainMe.profile, language: null, interface_language: "de" } });
    start("/account/profile");
    await screen.findByLabelText("Your language");
    expect(i18n.language).toBe("en");
  } finally {
    unship();
  }
});

test("where Bosh isn't in your language, it asks which of its own to show", async () => {
  // A second catalog, for the test alone.
  const unship = shipForTests("de");
  try {
    let now: Record<string, unknown> = { ...simon, language: "nl" };
    const sent = signedIn(
      {
        [`GET /api/v1/profiles/${SIMON}`]: () => ({ status: 200, body: now }),
        [`PATCH /api/v1/profiles/${SIMON}`]: (body) => {
          now = { ...now, ...(body as object) };
          return { status: 200, body: now };
        },
      },
      { ...mainMe, server: { language: "en" } },
    );
    start("/account/profile");
    const shown = (await screen.findByLabelText("Show Bosh in")) as HTMLSelectElement;
    // None chosen: the browser's, and English, the one it gives here, as well.
    expect([...shown.options].map((o) => o.textContent)).toEqual(["This browser's (English)", "English", "Deutsch"]);
    expect(lineBefore(shown)).toBe(1);
    expect(shown.value).toBe("");
    expect(screen.getByText("Bosh isn't in Dutch yet.")).toBeTruthy();
    await userEvent.selectOptions(shown, "de");
    await waitFor(() =>
      expect(sentTo(sent, `PATCH /api/v1/profiles/${SIMON}`)[0]?.body).toEqual({ interface_language: "de" }),
    );
    // And back to each browser's own.
    await userEvent.selectOptions(shown, "");
    await waitFor(() =>
      expect(sentTo(sent, `PATCH /api/v1/profiles/${SIMON}`)[1]?.body).toEqual({ interface_language: null }),
    );
    // In a language Bosh is in, there's nothing to ask.
    await userEvent.selectOptions(screen.getByLabelText("Your language"), "de");
    await waitFor(() => expect(screen.queryByLabelText("Show Bosh in")).toBeNull());
  } finally {
    unship();
  }
});

test("the libraries move and hide for this profile, and the sidebar follows", async () => {
  let items = [movies, shows];
  const sent = signedIn({
    "GET /api/v1/libraries": () => ({ status: 200, body: { items } }),
    [`PUT /api/v1/profiles/${SIMON}/libraries`]: (body) => {
      const { order, hidden } = body as { order: string[]; hidden: string[] };
      items = order.map((id) => ({ ...[movies, shows].find((l) => l.id === id)!, hidden: hidden.includes(id) }));
      return { status: 204 };
    },
  });
  start("/account/profile");
  const down = await screen.findByRole("button", { name: "Move Movies down" });
  expect(screen.getByRole("button", { name: "Move Movies up" }).hasAttribute("disabled")).toBe(true);
  await userEvent.click(down);
  await waitFor(() =>
    expect(sentTo(sent, `PUT /api/v1/profiles/${SIMON}/libraries`)[0]?.body).toEqual({
      order: ["l2", "l1"],
      hidden: [],
    }),
  );
  // Focus stays on the button pressed, in Movies' new row, though it can't go further down.
  await waitFor(() => expect(down.getAttribute("aria-disabled")).toBe("true"));
  expect(document.activeElement).toBe(down);

  await userEvent.click(screen.getByRole("switch", { name: "Show Shows" }));
  await waitFor(() =>
    expect(sentTo(sent, `PUT /api/v1/profiles/${SIMON}/libraries`)[1]?.body).toEqual({
      order: ["l2", "l1"],
      hidden: ["l2"],
    }),
  );
  const sidebar = screen.getByRole("navigation", { name: "Main navigation" });
  await waitFor(() => expect(within(sidebar).queryByRole("link", { name: "Shows" })).toBeNull());
  expect(within(sidebar).getByRole("link", { name: "Movies" })).toBeTruthy();
});

test("a PIN is set in a dialog that checks it first", async () => {
  let pin = false;
  const sent = signedIn({
    [`GET /api/v1/profiles/${SIMON}`]: () => ({ status: 200, body: { ...simon, has_pin: pin } }),
    [`PUT /api/v1/profiles/${SIMON}/pin`]: () => {
      pin = true;
      return { status: 204 };
    },
  });
  start("/account/profile");
  await userEvent.click(await screen.findByRole("button", { name: "Set a PIN…" }));
  const dialog = await screen.findByRole("dialog", { name: "Set Simon's PIN" });
  expect(within(dialog).getByRole("button", { name: "Save the PIN" }).getAttribute("aria-disabled")).toBe("true");
  await userEvent.type(within(dialog).getByLabelText("New PIN"), "12a");
  await userEvent.click(within(dialog).getByRole("button", { name: "Save the PIN" }));
  expect(await within(dialog).findByText("Use 4 to 6 digits.")).toBeTruthy();
  await userEvent.type(within(dialog).getByLabelText("New PIN"), "34");
  await userEvent.type(within(dialog).getByLabelText("Again"), "1243");
  await userEvent.click(within(dialog).getByRole("button", { name: "Save the PIN" }));
  expect(await within(dialog).findByText("The two don't match.")).toBeTruthy();
  await userEvent.clear(within(dialog).getByLabelText("Again"));
  await userEvent.type(within(dialog).getByLabelText("Again"), "1234");
  await userEvent.click(within(dialog).getByRole("button", { name: "Save the PIN" }));
  await waitFor(() => expect(sentTo(sent, `PUT /api/v1/profiles/${SIMON}/pin`)[0]?.body).toEqual({ pin: "1234" }));
  expect(await screen.findByRole("button", { name: "Change the PIN…" })).toBeTruthy();
});

test("the account's profiles: a new one starts at the main profile's limits, and opens its page", async () => {
  const priya = profile(PRIYA, "Priya");
  const sent = signedIn({
    ...limitsServer(PRIYA).routes,
    "POST /api/v1/account/profiles": () => ({ status: 201, body: priya }),
    [`GET /api/v1/profiles/${PRIYA}`]: () => ({ status: 200, body: priya }),
  });
  start("/account/profiles");
  expect(await screen.findByText("You · the main profile")).toBeTruthy();
  expect(screen.getByText("Member · PIN")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Add a profile" }));
  const dialog = await screen.findByRole("dialog", { name: "Add a profile" });
  expect(
    within(dialog).getByText(/Its limits start as yours \(every library and rating\), so narrow them on the next page/),
  ).toBeTruthy();
  const add = within(dialog).getByRole("button", { name: "Add, then set limits" });
  expect(add.getAttribute("aria-disabled")).toBe("true");
  await userEvent.type(within(dialog).getByLabelText("Name"), " {Enter}");
  expect(await within(dialog).findByText("Give the profile a name.")).toBeTruthy();
  await userEvent.type(within(dialog).getByLabelText("Name"), "Priya");
  await userEvent.click(within(dialog).getByRole("button", { name: "Add, then set limits" }));
  await waitFor(() => expect(at.current).toBe(`/account/profiles/${PRIYA}`));
  expect(sentTo(sent, "POST /api/v1/account/profiles")[0]?.body).toEqual({ name: "Priya" });
  expect(await screen.findByText("Added Priya.")).toBeTruthy();
  expect(await screen.findByRole("heading", { level: 2, name: "Libraries" })).toBeTruthy();
  expect(screen.getByRole("heading", { level: 2, name: "What Priya sees" })).toBeTruthy();
});

test("a profile the account can't add says why", async () => {
  signedIn({
    "POST /api/v1/account/profiles": () => ({
      status: 409,
      body: {
        code: "conflict",
        message: "An account has at most 50 profiles.",
        details: { reason: "too_many_profiles" },
      },
    }),
  });
  start("/account/profiles");
  await userEvent.click(await screen.findByRole("button", { name: "Add a profile" }));
  const dialog = await screen.findByRole("dialog", { name: "Add a profile" });
  await userEvent.type(within(dialog).getByLabelText("Name"), "Fifty-one");
  await userEvent.click(within(dialog).getByRole("button", { name: "Add, then set limits" }));
  expect(await within(dialog).findByText("An account has at most 50 profiles.")).toBeTruthy();
});

test("the main profile sets another's PIN without being asked for it, and removes the profile", async () => {
  const sent = signedIn({
    [`DELETE /api/v1/profiles/${KIDS}/pin`]: () => ({ status: 204 }),
    [`DELETE /api/v1/profiles/${KIDS}`]: () => ({ status: 204 }),
  });
  start(`/account/profiles/${KIDS}/profile`);
  expect(await screen.findByRole("heading", { level: 1, name: "Kids" })).toBeTruthy();
  expect(await screen.findByText(/You're never asked for it\./)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Change the PIN…" }));
  expect(await screen.findByText("4 to 6 digits. Tell Kids; you won't be asked for it.")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await userEvent.click(screen.getByRole("button", { name: "Remove it" }));
  await waitFor(() => expect(sentTo(sent, `DELETE /api/v1/profiles/${KIDS}/pin`)).toHaveLength(1));

  await userEvent.click(screen.getByRole("button", { name: "Remove Kids…" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove Kids?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Remove Kids" }));
  await waitFor(() => expect(at.current).toBe("/account/profiles"));
  expect(sentTo(sent, `DELETE /api/v1/profiles/${KIDS}`)).toHaveLength(1);
  expect(await screen.findByText("Removed Kids.")).toBeTruthy();
});

test("a profile that isn't on the account isn't anybody's here", async () => {
  signedIn({
    [`GET /api/v1/profiles/${PRIYA}`]: () => ({ status: 404, body: { code: "not_found", message: "Not there." } }),
  });
  start(`/account/profiles/${PRIYA}`);
  expect(await screen.findByRole("heading", { level: 1, name: "Nobody by that name" })).toBeTruthy();
});

test("changing the password signs out everywhere else unless unticked", async () => {
  const sent = signedIn({ "POST /api/v1/account/password": () => ({ status: 204 }) });
  start("/account/sign-in");
  const current = await screen.findByLabelText("Current password");
  const next = screen.getByLabelText("New password");
  const out = screen.getByRole("checkbox", { name: /^Sign out everywhere else/ }) as HTMLInputElement;
  expect(out.checked).toBe(true);
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
  expect(await screen.findByText("Enter your current password.")).toBeTruthy();
  await waitFor(() => expect(document.activeElement).toBe(current));
  await userEvent.type(current, "old password");
  await userEvent.type(next, "simon");
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
  expect(await screen.findByText("Use at least 8 characters.")).toBeTruthy();
  await userEvent.clear(next);
  await userEvent.type(next, "a much longer one");
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
  expect(await screen.findByText("Password changed. Everything else is signed out; this browser stays.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/password")[0]?.body).toEqual({
    current: "old password",
    new: "a much longer one",
    sign_out_elsewhere: true,
  });
  expect((current as HTMLInputElement).value).toBe("");

  await userEvent.type(current, "a much longer one");
  await userEvent.type(next, "another long one");
  await userEvent.click(out);
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
  expect(await screen.findByText("Password changed. Everything stays signed in.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/password")[1]?.body).toMatchObject({ sign_out_elsewhere: false });
});

test("a wrong current password, or a common new one, is said beside its field", async () => {
  let answer: { status: number; body: unknown } = {
    status: 422,
    body: { code: "wrong_password", message: "That isn't your password." },
  };
  signedIn({ "POST /api/v1/account/password": () => answer });
  start("/account/sign-in");
  const current = await screen.findByLabelText("Current password");
  await userEvent.type(current, "wrong");
  await userEvent.type(screen.getByLabelText("New password"), "password1");
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
  expect(await screen.findByText("That isn't your password.")).toBeTruthy();
  await waitFor(() => expect(document.activeElement).toBe(current));

  answer = {
    status: 422,
    body: {
      code: "invalid",
      message: "That password is too common.",
      details: { fields: { password: "That password is too common." } },
    },
  };
  await userEvent.click(screen.getByRole("button", { name: "Change password" }));
  expect(await screen.findByText("That password is too common.")).toBeTruthy();
  expect(screen.getByLabelText("New password").getAttribute("aria-invalid")).toBe("true");
  expect(screen.getByText("Not a common password").closest("li")?.className).toContain("text-danger");
});

test("changing the password: a refused field takes focus with its reason, whenever a frame comes, unless the person moved on", async () => {
  const it = held();
  signedIn({ "POST /api/v1/account/password": it.route });
  const { client } = start("/account/sign-in");
  const current = await screen.findByLabelText("Current password");
  const next = screen.getByLabelText("New password");
  framesAtOnce();
  await press("Change password");
  expect(focused()).toBe(current);
  expect(describedAs()).toMatch(/Enter your current password\./);
  await type("Current password", "wrong");
  await type("New password", "password1");
  await press("Change password");
  await it.answer(refused({ password: "That password is too common." }));
  await settled(client);
  expect(focused()).toBe(next);
  expect(describedAs()).toMatch(/That password is too common\./);
  await press("Change password");
  await it.answer(wrongPassword);
  await settled(client);
  expect(focused()).toBe(current);
  expect(describedAs()).toMatch(/That isn't your password\./);
  await press("Change password");
  await it.sent();
  const elsewhere = goElsewhere();
  await it.answer(wrongPassword);
  await settled(client);
  expect(current.getAttribute("aria-invalid")).toBe("true");
  expect(focused()).toBe(elsewhere);
});

test("sessions: where and when; one signed out, then everywhere else", async () => {
  let list = sessions;
  const sent = signedIn({
    "GET /api/v1/account/sessions": () => ({ status: 200, body: list }),
    "DELETE /api/v1/account/sessions/s2": () => {
      list = list.filter((s) => s.id !== "s2");
      return { status: 204 };
    },
    "POST /api/v1/account/sign-out-everywhere": () => {
      list = list.filter((s) => s.current);
      return { status: 204 };
    },
  });
  start("/account/sessions");
  expect(await screen.findByText("Chrome on a Mac")).toBeTruthy();
  expect(screen.getByText("This browser")).toBeTruthy();
  expect(screen.getByText("Safari on an iPhone")).toBeTruthy();
  const kids = screen.getByText("203.0.113.42").closest("small") as HTMLElement;
  expect(kids.textContent).toBe("Portugal · 203.0.113.42 · As Kids");
  expect(screen.getByRole("link", { name: "IP Geolocation by DB-IP" }).getAttribute("href")).toBe("https://db-ip.com");
  expect(screen.getByText(/in use now/)).toBeTruthy();
  // This browser has no Sign out of its own.
  expect(screen.getAllByRole("button", { name: /^Sign out Safari on an iPhone, last used/ })).toHaveLength(1);
  expect(screen.queryByRole("button", { name: /^Sign out Chrome/ })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: /^Sign out Safari on an iPhone/ }));
  await waitFor(() => expect(sentTo(sent, "DELETE /api/v1/account/sessions/s2")).toHaveLength(1));
  expect(await screen.findByText("No other browser is signed in.")).toBeTruthy();
});

test("signing out everywhere else asks first, then leaves only this browser", async () => {
  let list = sessions;
  const sent = signedIn({
    "GET /api/v1/account/sessions": () => ({ status: 200, body: list }),
    "POST /api/v1/account/sign-out-everywhere": () => {
      list = list.filter((s) => s.current);
      return { status: 204 };
    },
  });
  start("/account/sessions");
  await userEvent.click(await screen.findByRole("button", { name: "Sign out everywhere else…" }));
  const dialog = await screen.findByRole("dialog", { name: "Sign out everywhere else?" });
  expect(
    within(dialog).getByText(/1 other browser, every Jellyfin app and every app password stop at once/),
  ).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Sign out everywhere else" }));
  await waitFor(() => expect(sentTo(sent, "POST /api/v1/account/sign-out-everywhere")).toHaveLength(1));
  expect(await screen.findByText("Signed out everywhere else.")).toBeTruthy();
  expect(screen.queryByText("Safari on an iPhone")).toBeNull();
  expect(screen.getByText("No other browser is signed in.")).toBeTruthy();
  // What was said is worded as it's drawn, so new words for the language
  // redraw it (#206). The client has only English and keeps to it, so the
  // words change in place, as a language change redraws them.
  const was = i18n.t("account:sessions.everywhereSaid");
  try {
    i18n.addResource("en", "account", "sessions.everywhereSaid", "Other words.");
    await act(async () => void i18n.emit("languageChanged", "en"));
    expect(await screen.findByText("Other words.")).toBeTruthy();
  } finally {
    i18n.addResource("en", "account", "sessions.everywhereSaid", was);
    await act(async () => void i18n.emit("languageChanged", "en"));
  }
});

/** Another browser signed in to the account. */
const browser = (id: string, last_used: string) => ({ ...sessions[1]!, id, last_used });

test("signing out a session puts focus on the next one's button, else the one's before, however soon a frame comes", async () => {
  framesAtOnce();
  const it = held();
  let list = [
    sessions[0]!,
    browser("s2", "2026-11-04T07:55:00Z"),
    browser("s3", "2026-11-03T07:55:00Z"),
    browser("s4", "2026-11-02T07:55:00Z"),
  ];
  signedIn({
    "GET /api/v1/account/sessions": () => ({ status: 200, body: list }),
    "DELETE /api/v1/account/sessions/s2": it.route,
    "DELETE /api/v1/account/sessions/s3": it.route,
    "DELETE /api/v1/account/sessions/s4": it.route,
  });
  start("/account/sessions");
  await screen.findByText("Chrome on a Mac");
  const button = (id: string) => document.querySelector<HTMLButtonElement>(`li[data-session="${id}"] button`);
  const signOut = async (id: string, others: string[]) => {
    await userEvent.click(button(id)!);
    await it.sent();
    // The others are off until it's answered.
    await waitFor(() => expect(others.every((other) => button(other)!.disabled)).toBe(true));
    list = list.filter((s) => s.id !== id);
    await it.answer({ status: 204 });
    await waitFor(() => expect(button(id)).toBeNull());
    await waitFor(() => expect(others.some((other) => button(other)!.disabled)).toBe(false));
  };
  await signOut("s3", ["s2", "s4"]);
  expect(focused()).toBe(button("s4"));
  await signOut("s4", ["s2"]);
  expect(focused()).toBe(button("s2"));
  await signOut("s2", []);
  await waitFor(() => expect(focused()).toBe(screen.getByRole("heading", { level: 1, name: "Sessions" })));
});

test("focus moved on while a session is signed out stays there", async () => {
  const it = held();
  let list = [sessions[0]!, browser("s2", "2026-11-04T07:55:00Z"), browser("s3", "2026-11-03T07:55:00Z")];
  signedIn({
    "GET /api/v1/account/sessions": () => ({ status: 200, body: list }),
    "DELETE /api/v1/account/sessions/s2": it.route,
  });
  start("/account/sessions");
  await screen.findByText("Chrome on a Mac");
  await userEvent.click(document.querySelector('li[data-session="s2"] button')!);
  await it.sent();
  const elsewhere = goElsewhere();
  list = list.filter((s) => s.id !== "s2");
  await it.answer({ status: 204 });
  await waitFor(() => expect(document.querySelector('li[data-session="s2"]')).toBeNull());
  expect(focused()).toBe(elsewhere);
});

test("a session that couldn't be signed out says why", async () => {
  signedIn({
    "DELETE /api/v1/account/sessions/s2": () => ({
      status: 404,
      body: { code: "not_found", message: "That session has ended already." },
    }),
  });
  start("/account/sessions");
  const out = await screen.findByRole("button", { name: /^Sign out Safari on an iPhone/ });
  await userEvent.click(out);
  expect(await screen.findByText("That session has ended already.")).toBeTruthy();
  expect(focused()).toBe(out);
});

test("a session that couldn't be signed out, and goes once someone does something else, leaves focus alone", async () => {
  let list = [sessions[0]!, browser("s2", "2026-11-04T07:55:00Z"), browser("s3", "2026-11-03T07:55:00Z")];
  signedIn({
    "GET /api/v1/account/sessions": () => ({ status: 200, body: list }),
    "DELETE /api/v1/account/sessions/s2": () => ({ status: 500, body: { code: "failed", message: "Try again." } }),
  });
  const { client } = start("/account/sessions");
  await screen.findByText("Chrome on a Mac");
  await userEvent.click(document.querySelector('li[data-session="s2"] button')!);
  await screen.findByText("Try again.");
  await userEvent.click(document.body);
  list = list.filter((s) => s.id !== "s2");
  await act(() => client.invalidateQueries());
  await waitFor(() => expect(document.querySelector('li[data-session="s2"]')).toBeNull());
  expect(focused()).toBe(document.body);
});

test("someone who scrolled away while a session was signed out isn't brought back to the list", async () => {
  const it = held();
  let list = [sessions[0]!, browser("s2", "2026-11-04T07:55:00Z"), browser("s3", "2026-11-03T07:55:00Z")];
  signedIn({
    "GET /api/v1/account/sessions": () => ({ status: 200, body: list }),
    "DELETE /api/v1/account/sessions/s2": it.route,
  });
  start("/account/sessions");
  await screen.findByText("Chrome on a Mac");
  await userEvent.click(document.querySelector('li[data-session="s2"] button')!);
  await it.sent();
  fireEvent.scroll(document);
  const focus = vi.spyOn(HTMLElement.prototype, "focus");
  onTestFinished(() => focus.mockRestore());
  list = list.filter((s) => s.id !== "s2");
  await it.answer({ status: 204 });
  const next = document.querySelector('li[data-session="s3"] button');
  await waitFor(() => expect(focused()).toBe(next));
  expect(focus.mock.calls.at(-1)).toEqual([{ preventScroll: true }]);
});

test("browsers are named as people know them", () => {
  expect(browserOf("Mozilla/5.0 (Windows NT 10.0; Win64; x64; rv:133.0) Gecko/20100101 Firefox/133.0")).toEqual({
    name: "Firefox on Windows",
    icon: "computer",
  });
  expect(
    browserOf(
      "Mozilla/5.0 (SMART-TV; Linux; Tizen 8.0) AppleWebKit/537.36 (KHTML, like Gecko) SamsungBrowser/7.0 TV Safari/537.36",
    ),
  ).toEqual({
    name: "Samsung Internet on a TV",
    icon: "tv",
  });
  expect(browserOf("curl/8.0").name).toBe("A browser");
});

const waiting = {
  id: "c0000000-0000-4000-8000-000000000009",
  app: "Swiftfin",
  version: "1.3.0",
  device: "Living Room Apple TV",
  address: "203.0.113.42",
  home_network: false,
  created: new Date().toISOString(),
  expires: new Date(Date.now() + 9 * 60_000).toISOString(),
  ends_in: 540,
};

test("Quick Connect looks a code up, says where it came from, and approves it as a profile", async () => {
  const sent = signedIn({
    "POST /api/v1/quick-connect/lookup": (body) =>
      (body as { code: string }).code === "482913"
        ? { status: 200, body: waiting }
        : { status: 404, body: { code: "not_found", message: "No app.", details: { reason: "code_not_waiting" } } },
    "POST /api/v1/quick-connect/approve": () => ({ status: 200, body: { profile: { id: KIDS, name: "Kids" } } }),
  });
  start("/account/quick-connect");
  expect(await screen.findByText("Only for an app in front of you.")).toBeTruthy();
  const field = screen.getByLabelText("Code from the app");
  await userEvent.type(field, "12345");
  await userEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Type the 6 digits the app shows.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/quick-connect/lookup")).toHaveLength(0);
  await userEvent.type(field, "0");
  await userEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText(/No app is waiting with that code/)).toBeTruthy();

  await userEvent.clear(field);
  await userEvent.type(field, "482 913");
  await userEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { level: 2, name: /Swiftfin/ })).toBeTruthy();
  expect(screen.getByText("Says it's on Living Room Apple TV")).toBeTruthy();
  expect(screen.getByText("This app asked from outside your home.")).toBeTruthy();
  expect(screen.getByText("Is this code on a screen in front of you right now?")).toBeTruthy();
  // Kids asks for its PIN even from here, as the server says.
  await userEvent.click(await screen.findByRole("radio", { name: /Kids/ }));
  await userEvent.click(screen.getByRole("button", { name: "Approve as Kids" }));
  expect(await screen.findByText("Type Kids' PIN.")).toBeTruthy();
  await userEvent.type(screen.getByLabelText("Kids' PIN"), "4321");
  await userEvent.click(screen.getByRole("button", { name: "Approve as Kids" }));
  expect(await screen.findByText("Swiftfin on Living Room Apple TV is signing in as Kids.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/quick-connect/approve")[0]?.body).toEqual({
    request: waiting.id,
    code: "482913",
    profile: KIDS,
    pin: "4321",
  });
  await userEvent.click(screen.getByRole("button", { name: "Enter another code" }));
  expect((screen.getByLabelText("Code from the app") as HTMLInputElement).value).toBe("");
});

test("an approval is undone straight after", async () => {
  const sent = signedIn({
    "POST /api/v1/quick-connect/lookup": () => ({ status: 200, body: waiting }),
    "POST /api/v1/quick-connect/approve": () => ({ status: 200, body: { profile: { id: KIDS, name: "Kids" } } }),
    "POST /api/v1/quick-connect/undo": () => ({ status: 204 }),
  });
  start("/account/quick-connect");
  await userEvent.type(await screen.findByLabelText("Code from the app"), "482913");
  await userEvent.click(screen.getByRole("button", { name: "Continue" }));
  await userEvent.click(await screen.findByRole("button", { name: /Approve as/ }));
  await userEvent.click(await screen.findByRole("button", { name: "Undo" }));
  expect(await screen.findByText("Undone: Swiftfin on Living Room Apple TV isn't signed in.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/quick-connect/undo")[0]?.body).toEqual({ request: waiting.id });
  await userEvent.click(screen.getByRole("button", { name: "Enter another code" }));
  expect((screen.getByLabelText("Code from the app") as HTMLInputElement).value).toBe("");
});

test("too many wrong codes lock Quick Connect for a while", async () => {
  signedIn({
    "POST /api/v1/quick-connect/lookup": () => ({
      status: 429,
      headers: { "Retry-After": "600" },
      body: { code: "too_many_requests", message: "Too many.", details: { reason: "quick_connect_locked" } },
    }),
  });
  start("/account/quick-connect");
  await userEvent.type(await screen.findByLabelText("Code from the app"), "111111");
  await userEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Too many wrong codes.")).toBeTruthy();
  expect(screen.getByText(/Try again in 10 minutes/)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Continue" })).toBeNull();
});

test("Quick Connect's address fills the code in, through signing in", async () => {
  let signedInYet = false;
  signedIn({
    "GET /api/v1/me": () =>
      signedInYet
        ? { status: 200, body: mainMe }
        : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: "Home" } }),
    "GET /api/v1/account/profiles": () => ({
      status: 200,
      body: [{ id: SIMON, name: "Simon", role: "owner", main: true, current: true, pin_needed: false }],
    }),
    "POST /api/v1/auth/sign-in": () => {
      signedInYet = true;
      return { status: 200, body: mainMe };
    },
    "POST /api/v1/quick-connect/lookup": () => ({ status: 200, body: { ...waiting, home_network: true } }),
  });
  start("/quick-connect/482913");
  await userEvent.type(await screen.findByLabelText("Sign-in name"), "simon");
  await userEvent.type(screen.getByLabelText("Password"), "correct horse");
  await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
  await waitFor(() => expect(at.current).toBe("/account/quick-connect"));
  const field = (await screen.findByLabelText("Code from the app")) as HTMLInputElement;
  expect(field.value).toBe("482 913");
  // Filled in only: looking it up stays the person's step.
  expect(screen.queryByRole("heading", { level: 2, name: /Swiftfin/ })).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Home network")).toBeTruthy();
  expect(screen.queryByText("This app asked from outside your home.")).toBeNull();
});

test("Quick Connect turned off says so", async () => {
  signedIn({
    "POST /api/v1/quick-connect/lookup": () => ({
      status: 403,
      body: { code: "forbidden", message: "Off.", details: { reason: "quick_connect_off" } },
    }),
  });
  start("/account/quick-connect");
  await userEvent.type(await screen.findByLabelText("Code from the app"), "111111");
  await userEvent.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Quick Connect is off on this server.")).toBeTruthy();
  expect(screen.getByText(/Turn it on in Settings → Other apps/)).toBeTruthy();
});

test("a lock lifts on its own when it ends, and a code that ends while checked goes back", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let lookups = 0;
  signedIn({
    "POST /api/v1/quick-connect/lookup": () =>
      ++lookups === 1
        ? {
            status: 429,
            headers: { "Retry-After": "60" },
            body: { code: "too_many_requests", message: "Too many.", details: { reason: "quick_connect_locked" } },
          }
        : { status: 200, body: { ...waiting, ends_in: 30 } },
  });
  start("/account/quick-connect");
  const user = userEvent.setup({ advanceTimers: vi.advanceTimersByTime });
  await user.type(await screen.findByLabelText("Code from the app"), "111111");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByText("Too many wrong codes.")).toBeTruthy();
  await vi.advanceTimersByTimeAsync(61_000);
  expect(await screen.findByRole("button", { name: "Continue" })).toBeTruthy();
  await user.type(screen.getByLabelText("Code from the app"), "482913");
  await user.click(screen.getByRole("button", { name: "Continue" }));
  expect(await screen.findByRole("heading", { level: 2, name: /Swiftfin/ })).toBeTruthy();
  await vi.advanceTimersByTimeAsync(31_000);
  expect(await screen.findByLabelText("Code from the app")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /Approve as/ })).toBeNull();
  expect(screen.getByText(/That code ended before it was approved/)).toBeTruthy();
  vi.useRealTimers();
});

// Apps and devices ----------------------------------------------------------

const jellyfinApps = [
  {
    id: "j1",
    app: "Infuse",
    device: "Living Room Apple TV",
    version: "8.1",
    profile: { id: SIMON, name: "Simon" },
    signed_in_by: { by: "quick_connect", approved_by: { id: SIMON, name: "Simon" } },
    address: "192.168.1.51",
    home_network: true,
    place: { kind: "home" },
    created: "2026-10-14T20:00:00Z",
    last_used: "2026-11-23T21:10:00Z",
  },
  {
    id: "j2",
    app: "Home Assistant",
    device: "homeassistant",
    version: "2026.11.3",
    profile: { id: SIMON, name: "Simon" },
    signed_in_by: { by: "app_password", app_password: { id: "w1", name: "Home Assistant" } },
    address: "192.168.1.9",
    home_network: true,
    created: "2026-11-02T11:30:00Z",
    last_used: "2026-11-24T06:00:00Z",
  },
];
const appPasswords = [
  {
    id: "w1",
    name: "Home Assistant",
    profile: { id: SIMON, name: "Simon" },
    created: "2026-11-02T11:30:00Z",
    last_used: "2026-11-24T06:00:00Z",
    apps: 1,
  },
];

test("apps and devices lists Jellyfin apps and app passwords, and ends one after asking", async () => {
  let apps = { jellyfin: jellyfinApps, app_passwords: appPasswords };
  const sent = signedIn({
    "GET /api/v1/account/apps": () => ({ status: 200, body: apps }),
    "DELETE /api/v1/account/app-passwords/w1": () => {
      apps = { jellyfin: jellyfinApps.filter((a) => a.id !== "j2"), app_passwords: [] };
      return { status: 204 };
    },
  });
  start("/account/apps");
  expect(await screen.findByRole("heading", { level: 1, name: "Apps and devices" })).toBeTruthy();
  const jellyfin = await screen.findByRole("region", { name: "Jellyfin apps" });
  expect(within(jellyfin).getByText("Infuse")).toBeTruthy();
  expect(within(jellyfin).getByText(/Approved by Simon with Quick Connect/)).toBeTruthy();
  expect(within(jellyfin).getByText(/the app password Home Assistant/)).toBeTruthy();
  expect(within(jellyfin).getByText("192.168.1.51").parentElement?.parentElement?.textContent).toBe(
    "Home network · 192.168.1.51",
  );
  const passwords = screen.getByRole("region", { name: "App passwords" });
  expect(within(passwords).getByText(/1 app signed in/)).toBeTruthy();

  await userEvent.click(within(passwords).getByRole("button", { name: "End the app password Home Assistant" }));
  const dialog = await screen.findByRole("dialog", { name: "End Home Assistant?" });
  expect(within(dialog).getByText(/the app it signed in is signed out/)).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "End Home Assistant" }));
  await waitFor(() => expect(sentTo(sent, "DELETE /api/v1/account/app-passwords/w1")).toHaveLength(1));
  await waitFor(() => expect(screen.queryByText(/the app password Home Assistant/)).toBeNull());
  expect(within(screen.getByRole("region", { name: "App passwords" })).getByText("None.")).toBeTruthy();
});

test("ending an app puts focus on the next one's button, over both lists, else the one's before", async () => {
  framesAtOnce();
  const it = held();
  // This one signed in on its own, so it stays as the app password goes.
  const own = { ...jellyfinApps[1]!, signed_in_by: { by: "password" } };
  let apps = { jellyfin: [jellyfinApps[0]!, own], app_passwords: appPasswords };
  signedIn({
    "GET /api/v1/account/apps": () => ({ status: 200, body: apps }),
    "DELETE /api/v1/account/jellyfin-apps/j1": it.route,
    "DELETE /api/v1/account/jellyfin-apps/j2": it.route,
    "DELETE /api/v1/account/app-passwords/w1": it.route,
  });
  start("/account/apps");
  await screen.findByRole("region", { name: "Jellyfin apps" });
  const button = (id: string) => document.querySelector<HTMLButtonElement>(`li[data-app="${id}"] button`);
  const end = async (id: string, others: string[]) => {
    await userEvent.click(button(id)!);
    await userEvent.click(within(await screen.findByRole("dialog")).getByRole("button", { name: /^End / }));
    await it.sent();
    await waitFor(() => expect(others.every((other) => button(other)!.disabled)).toBe(true));
    apps = {
      jellyfin: apps.jellyfin.filter((a) => a.id !== id),
      app_passwords: apps.app_passwords.filter((p) => p.id !== id),
    };
    await it.answer({ status: 204 });
    await waitFor(() => expect(button(id)).toBeNull());
    await waitFor(() => expect(others.some((other) => button(other)!.disabled)).toBe(false));
  };
  await end("j1", ["j2", "w1"]);
  expect(focused()).toBe(button("j2"));
  await end("w1", ["j2"]);
  expect(focused()).toBe(button("j2"));
  await end("j2", []);
  await waitFor(() => expect(focused()).toBe(screen.getByRole("heading", { level: 1, name: "Apps and devices" })));
});

test("an app that had ended already: its question says so, then focus goes to the next one's button", async () => {
  const own = { ...jellyfinApps[1]!, signed_in_by: { by: "password" } };
  let apps = { jellyfin: [jellyfinApps[0]!, own], app_passwords: [] };
  let asked = 0;
  signedIn({
    "GET /api/v1/account/apps": () => ({ status: 200, body: apps }),
    "DELETE /api/v1/account/jellyfin-apps/j1": () => {
      asked += 1;
      apps = { ...apps, jellyfin: [own] };
      return { status: 404, body: { code: "not_found", message: "That app has ended already." } };
    },
  });
  start("/account/apps");
  await screen.findByRole("region", { name: "Jellyfin apps" });
  const button = (id: string) => document.querySelector<HTMLButtonElement>(`li[data-app="${id}"] button`);
  await userEvent.click(button("j1")!);
  const dialog = await screen.findByRole("dialog");
  await userEvent.click(within(dialog).getByRole("button", { name: /^End / }));
  await within(dialog).findByText("That app has ended already.");
  await waitFor(() => expect(button("j1")).toBeNull());
  // Pressed again there, it changes nothing.
  await userEvent.click(within(dialog).getByRole("button", { name: /^End / }));
  await waitFor(() => expect(asked).toBe(2));
  await within(dialog).findByText("That app has ended already.");
  await userEvent.click(within(dialog).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(focused()).toBe(button("j2")));
});

test("a new app password is named, shown once with where to type it, and forgotten on leaving", async () => {
  const made = {
    id: "w2",
    name: "Home Assistant",
    profile: { id: SIMON, name: "Simon" },
    created: now.toISOString(),
    last_used: null,
    apps: 0,
  };
  let listed: (typeof made)[] = [];
  const sent = signedIn({
    "GET /api/v1/account/apps": () => ({ status: 200, body: { jellyfin: [], app_passwords: listed } }),
    "POST /api/v1/account/app-passwords": () => {
      listed = [made];
      return { status: 201, body: { app_password: made, password: "h7qk-m2xp-9wtd-r4nb-c8fz-j3vs" } };
    },
  });
  start("/account/apps");
  await userEvent.click(await screen.findByRole("button", { name: "New app password…" }));
  const dialog = await screen.findByRole("dialog", { name: "New app password" });
  // Nothing to save yet; then only a space, which isn't a name.
  const make = within(dialog).getByRole("button", { name: "Make the password" });
  expect(make.getAttribute("aria-disabled")).toBe("true");
  await userEvent.type(within(dialog).getByLabelText("What's it for?"), " {Enter}");
  expect(await within(dialog).findByText("Name it for the app it's for.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/app-passwords")).toHaveLength(0);
  expect((within(dialog).getByLabelText("What's it for?") as HTMLInputElement).placeholder).toBe("");
  expect(within(dialog).getByText(/For an app that asks only for a name and password: it signs in as/)).toBeTruthy();
  await userEvent.type(within(dialog).getByLabelText("What's it for?"), "Home Assistant");
  await userEvent.click(within(dialog).getByRole("button", { name: "Make the password" }));
  await waitFor(() =>
    expect(sentTo(sent, "POST /api/v1/account/app-passwords")[0]?.body).toEqual({ name: "Home Assistant" }),
  );

  const shown = await screen.findByRole("region", { name: "App password for Home Assistant" });
  const field = within(shown).getByLabelText<HTMLInputElement>("The app password");
  expect(shown.textContent).not.toContain("only in Jellyfin apps");
  expect(field.value).toBe("h7qk-m2xp-9wtd-r4nb-c8fz-j3vs");
  expect(document.activeElement).toBe(field);
  expect(shown.textContent).toContain(
    "sign in to Bosh as a Jellyfin server with the name simon and this as the password",
  );
  expect(within(shown).getByText("You won't see it again.")).toBeTruthy();
  const writeText = vi.fn(() => Promise.resolve());
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  await userEvent.click(within(shown).getByRole("button", { name: "Copy" }));
  expect(writeText).toHaveBeenCalledWith("h7qk-m2xp-9wtd-r4nb-c8fz-j3vs");
  expect(await within(shown).findByText("Copied.")).toBeTruthy();
  expect(within(screen.getByRole("region", { name: "App passwords" })).getByText("Home Assistant")).toBeTruthy();

  // Leaving the page forgets it.
  await userEvent.click(screen.getAllByRole("link", { name: "Sessions" })[0]!);
  await screen.findByRole("heading", { level: 1, name: "Sessions" });
  await userEvent.click(screen.getAllByRole("link", { name: "Apps and devices" })[0]!);
  await screen.findByRole("heading", { level: 1, name: "Apps and devices" });
  expect(screen.queryByText("h7qk-m2xp-9wtd-r4nb-c8fz-j3vs")).toBeNull();
  expect(screen.queryByDisplayValue("h7qk-m2xp-9wtd-r4nb-c8fz-j3vs")).toBeNull();
});

test("a profile that isn't the main one has its own apps and devices", async () => {
  const own = {
    ...appPasswords[0],
    id: "w3",
    name: "Kodi",
    profile: { id: KIDS, name: "Kids" },
    apps: 0,
    last_used: null,
  };
  signedIn(
    { "GET /api/v1/account/apps": () => ({ status: 200, body: { jellyfin: [], app_passwords: [own] } }) },
    kidsMe,
  );
  start("/account/apps");
  expect(await screen.findByText("The devices signed in as you.")).toBeTruthy();
  const passwords = await screen.findByRole("region", { name: "App passwords" });
  expect(within(passwords).getByText("Kodi")).toBeTruthy();
  expect(within(passwords).getByText(/not used yet/)).toBeTruthy();
  expect(within(screen.getByRole("region", { name: "Jellyfin apps" })).getByText("None.")).toBeTruthy();
});

test("Quick Connect names the country an app asked from, in bold, with the list's credit", async () => {
  const dbip = { text: "IP Geolocation by DB-IP", link: "https://db-ip.com" };
  signedIn({
    "POST /api/v1/quick-connect/lookup": () => ({
      status: 200,
      body: { ...waiting, place: { kind: "country", country: "PT", places_by: dbip } },
    }),
  });
  start("/account/quick-connect");
  await userEvent.type(await screen.findByLabelText("Code from the app"), "482913");
  await userEvent.click(screen.getByRole("button", { name: "Continue" }));
  const from = (await screen.findByText("Portugal")).closest("dd") as HTMLElement;
  expect(screen.getByText("Portugal").tagName).toBe("STRONG");
  expect(from.textContent).toBe("Portugal · 203.0.113.42");
  expect(screen.getByText("This app asked from outside your home.")).toBeTruthy();
  expect(screen.getByRole("link", { name: "IP Geolocation by DB-IP" }).getAttribute("href")).toBe("https://db-ip.com");
});

test("Quick Connect from a private network that isn't the home's says so, cautions, and credits no list", async () => {
  signedIn({
    "POST /api/v1/quick-connect/lookup": () => ({
      status: 200,
      body: { ...waiting, address: "10.8.0.6", home_network: false, place: { kind: "private" } },
    }),
  });
  start("/account/quick-connect");
  await userEvent.type(await screen.findByLabelText("Code from the app"), "482913");
  await userEvent.click(screen.getByRole("button", { name: "Continue" }));
  const from = (await screen.findByText("Private network")).closest("dd") as HTMLElement;
  expect(from.textContent).toBe("Private network · 10.8.0.6");
  expect(screen.getByText("This app asked from outside your home.")).toBeTruthy();
  expect(screen.queryByText(/^Places:/)).toBeNull();
});

const tailscaleLink = {
  provider: "t0000000-0000-4000-8000-000000000001",
  kind: "tailscale",
  provider_name: "Tailscale",
  name: "simon@example.com",
  created: "2026-11-02T20:10:00Z",
  sessions: 2,
  can_unlink: true,
};

test("Account → Sign-in links this device's Tailscale user, after asking", async () => {
  let linked = false;
  const sent = signedIn({
    "GET /api/v1/account/sign-in": () => ({
      status: 200,
      body: { password: true, links: linked ? [tailscaleLink] : [] },
    }),
    "POST /api/v1/auth/tailscale/device": () => ({
      status: 200,
      body: { state: "unlinked", login: "simon@example.com", address: "http://bosh.example.ts.net:2674" },
    }),
    "POST /api/v1/account/sign-in/tailscale": () => {
      linked = true;
      return { status: 200, body: { login: "simon@example.com" } };
    },
  });
  start("/account/sign-in");
  expect(await screen.findByRole("heading", { name: "Tailscale" })).toBeTruthy();
  expect(screen.getByText(/This device is signed in to Tailscale as/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Link simon@example.com…" }));
  const dialog = await screen.findByRole("dialog", { name: "Link simon@example.com?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Link it" }));
  expect(await screen.findByText("Linked. This device offers to sign you in from now on.")).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/sign-in/tailscale")).toHaveLength(1);
  expect(await screen.findByText(/Linked to/)).toBeTruthy();
});

test("Account → Sign-in unlinks Tailscale, signing out the browsers it signed in when ticked", async () => {
  let linked = true;
  const sent = signedIn({
    "GET /api/v1/account/sign-in": () => ({
      status: 200,
      body: { password: true, links: linked ? [tailscaleLink] : [] },
    }),
    "POST /api/v1/auth/tailscale/device": () => ({ status: 200, body: { state: "away" } }),
    [`DELETE /api/v1/account/sign-in/links/${tailscaleLink.provider}`]: () => {
      linked = false;
      return { status: 200, body: { signed_out: 2 } };
    },
  });
  start("/account/sign-in");
  expect(await screen.findByText(/Any browser on a device signed in to Tailscale as that user/)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Unlink…" }));
  const dialog = await screen.findByRole("dialog", { name: "Unlink Tailscale?" });
  await userEvent.click(within(dialog).getByRole("checkbox", { name: /Also sign out the 2 other browsers/ }));
  await userEvent.click(within(dialog).getByRole("button", { name: "Unlink" }));
  expect(await screen.findByText("Unlinked. The other browsers it signed in are signed out.")).toBeTruthy();
  expect(
    sent.find((s) => s.route === `DELETE /api/v1/account/sign-in/links/${tailscaleLink.provider}`)?.url.search,
  ).toBe("?sign_out=true");
});

test("Account → Sign-in off the tailnet says where to open Bosh to link Tailscale, and nothing while it's off", async () => {
  signedIn({
    "GET /api/v1/account/sign-in": () => ({ status: 200, body: { password: true, links: [] } }),
    "POST /api/v1/auth/tailscale/device": () => ({
      status: 200,
      body: { state: "away", address: "http://bosh.example.ts.net:2674" },
    }),
  });
  start("/account/sign-in");
  expect(await screen.findByText("http://bosh.example.ts.net:2674")).toBeTruthy();
  cleanup();
  signedIn({
    "GET /api/v1/account/sign-in": () => ({ status: 200, body: { password: true, links: [] } }),
  });
  start("/account/sign-in");
  expect(await screen.findByLabelText("Current password")).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "Tailscale" })).toBeNull();
});

test("this browser is named under Apps and devices, and emptied has its own name again", async () => {
  const browser = `/api/v1/devices/${deviceId()}`;
  const own = "Safari on Mac";
  let name = own;
  const view = () => ({
    id: deviceId(),
    kind: "browser",
    name,
    own_name: own,
    seen: 1,
    keeps_downloads: false,
    remove_watched: false,
    may_download: true,
    downloads: [],
  });
  const sent = signedIn({
    "GET /api/v1/account/apps": () => ({ status: 200, body: { jellyfin: [], app_passwords: [] } }),
    [`GET ${browser}`]: () => ({ status: 200, body: view() }),
    [`PATCH ${browser}`]: (body) => {
      name = (body as { name: string | null }).name ?? own;
      return { status: 200, body: view() };
    },
  });
  start("/account/apps");
  const section = await screen.findByRole("region", { name: "This browser" });
  const field = within(section).getByLabelText<HTMLInputElement>("Name");
  await waitFor(() => expect(field.disabled).toBe(false));
  expect(field.value).toBe("");
  expect(field.placeholder).toMatch(/ on |A browser/);
  await userEvent.type(field, "Studio  Mac{Enter}");
  await waitFor(() => expect(sentTo(sent, `PATCH ${browser}`)[0]?.body).toEqual({ name: "Studio Mac" }));
  await userEvent.clear(field);
  await userEvent.tab();
  await waitFor(() => expect(sentTo(sent, `PATCH ${browser}`)[1]?.body).toEqual({ name: null }));
  expect(field.value).toBe("");
});

test("this browser waits to be named until the server has it", async () => {
  const sent = signedIn({
    "GET /api/v1/account/apps": () => ({ status: 200, body: { jellyfin: [], app_passwords: [] } }),
  });
  const { client } = start("/account/apps");
  const section = await screen.findByRole("region", { name: "This browser" });
  const field = within(section).getByLabelText<HTMLInputElement>("Name");
  // Asked for, and the server has none by that id yet.
  await waitFor(() => expect(sentTo(sent, `GET /api/v1/devices/${deviceId()}`)).toHaveLength(1));
  await settled(client);
  expect(field.disabled).toBe(true);
  expect(within(section).queryByRole("alert")).toBeNull();
});

test("Email asks again before discarding a pending change and keeps the verified address", async () => {
  const email = {
    verified: "alex@example.com",
    pending: "sam@example.com",
    configured: false,
    has_address: false,
    sent: false,
    expired: false,
    failed: false,
  };
  const sent = signedIn({
    "GET /api/v1/account/email": () => ({ status: 200, body: email }),
    "GET /api/v1/auth/sso": () => ({ status: 200, body: { ways: [] } }),
    "POST /api/v1/account/email": () => ({ status: 200, body: { ...email, pending: null } }),
  });
  start("/account/email");
  expect(await screen.findByText(email.pending)).toBeTruthy();
  expect(screen.getByText(email.verified)).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Send verification link" })).toBeNull();
  const discard = screen.getByRole("button", { name: "Discard pending address…" });
  await userEvent.click(discard);
  const field = await screen.findByLabelText("Current password");
  await waitFor(() => expect(document.activeElement).toBe(field));
  act(() => void screen.getByRole("dialog").dispatchEvent(new Event("cancel", { cancelable: true })));
  await waitFor(() => expect(screen.queryByRole("dialog")).toBeNull());
  expect(sentTo(sent, "POST /api/v1/account/email")).toHaveLength(0);
  await userEvent.click(discard);
  await userEvent.type(await screen.findByLabelText("Current password"), "sample password");
  await userEvent.click(screen.getByRole("button", { name: "Discard pending address" }));
  expect(await screen.findByText("Change canceled.")).toBeTruthy();
  expect(screen.queryByText(email.pending)).toBeNull();
  expect(screen.getByText(email.verified)).toBeTruthy();
  expect(sentTo(sent, "POST /api/v1/account/email")[0]?.body).toMatchObject({
    action: "discard",
    password: "sample password",
  });
});

test("an address that's there already, or that the server refuses, is said beside it", async () => {
  const email = { verified: "alex@example.com", pending: null, configured: true, has_address: true };
  const sent = signedIn({
    "GET /api/v1/account/email": () => ({ status: 200, body: email }),
    "GET /api/v1/auth/sso": () => ({ status: 200, body: { ways: [] } }),
    "POST /api/v1/account/email": () => ({
      status: 422,
      body: { code: "invalid", message: "Check it", details: { fields: { email: "Enter one valid email address." } } },
    }),
  });
  start("/account/email");
  await userEvent.click(await screen.findByRole("button", { name: "Change address" }));
  const field = screen.getByLabelText("New email address");
  await userEvent.type(field, "alex@example.com");
  await userEvent.click(screen.getByRole("button", { name: "Send verification link" }));
  expect(screen.getByText("Enter a different email address.")).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  await userEvent.clear(field);
  await userEvent.type(field, "sam@example.com");
  expect(screen.queryByText("Enter a different email address.")).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Send verification link" }));
  await userEvent.type(await screen.findByLabelText("Current password"), "sample password");
  await userEvent.click(screen.getByRole("button", { name: "Confirm" }));
  expect(await screen.findByText("Enter one valid email address.")).toBeTruthy();
  expect(screen.queryByRole("dialog")).toBeNull();
  expect((screen.getByLabelText("New email address") as HTMLInputElement).value).toBe("sam@example.com");
  expect(sentTo(sent, "POST /api/v1/account/email")).toHaveLength(1);
  // Gone as it's put right, and with the form.
  await userEvent.type(screen.getByLabelText("New email address"), "x");
  expect(screen.queryByText("Enter one valid email address.")).toBeNull();
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  expect(screen.queryByText("Enter one valid email address.")).toBeNull();
  expect(screen.queryByText("Check it")).toBeNull();
});

test("with password sign-in off, a change of email doesn't ask for a password", async () => {
  signedIn({
    "GET /api/v1/account/email": () => ({ status: 200, body: { verified: "alex@example.com", pending: null } }),
    "GET /api/v1/auth/sso": () => ({ status: 200, body: { ways: [] } }),
    "GET /api/v1/auth/sign-in-options": () => ({
      status: 200,
      body: { password: false, owner_password: false, home: false },
    }),
  });
  start("/account/email");
  await userEvent.click(await screen.findByRole("button", { name: "Remove address…" }));
  expect(await screen.findByText(/Your sign-in provider is unavailable/)).toBeTruthy();
  expect(screen.queryByLabelText("Current password")).toBeNull();
  expect(screen.queryByRole("button", { name: "Remove email" })).toBeNull();
});

test("verifying an address says so on Email", async () => {
  const address = "alex@example.com";
  signedIn({
    "POST /api/v1/account/email/verify": () => ({ status: 200, body: { address } }),
    "GET /api/v1/account/email": () => ({ status: 200, body: { verified: address, pending: null } }),
  });
  start("/account/email/verify#sample");
  await userEvent.click(await screen.findByRole("button", { name: "Verify email" }));
  expect(await screen.findByText("Email verified.")).toBeTruthy();
  await waitFor(() => expect(document.activeElement?.textContent).toContain("Email verified."));
  // Once: what a reload would start from doesn't say it.
  await waitFor(() => expect(at.state).toBeNull());
  expect(screen.getByText("Email verified.")).toBeTruthy();
});

test("an email link needs an explicit confirmation and a stale answer shows no address", async () => {
  const sent = signedIn({
    "POST /api/v1/account/email/verify": (body) => ({
      status: 200,
      body: { address: (body as { confirm: boolean }).confirm ? null : "alex@example.com" },
    }),
    "GET /api/v1/account/email": () => ({
      status: 200,
      body: { verified: "sam@example.com", pending: "alex@example.com", configured: true, has_address: true },
    }),
  });
  start("/account/email/verify#sample");
  const verify = await screen.findByRole("button", { name: "Verify email" });
  expect(sentTo(sent, "POST /api/v1/account/email/verify")[0]?.body).toEqual({ token: "sample", confirm: false });
  await userEvent.click(verify);
  expect(await screen.findByText(/expired or was already used/)).toBeTruthy();
  expect(screen.queryByText(/@example.com/)).toBeNull();
  expect(screen.getByRole("button", { name: "Send another link" })).toBeTruthy();
});

test("secondary profiles cannot open Email", async () => {
  const sent = signedIn({}, kidsMe);
  start("/account/email");
  expect(await screen.findByText("Nothing here")).toBeTruthy();
  expect(sent.some((s) => s.route.includes("/account/email"))).toBe(false);
});

test("a verification link opened by another profile isn't inspected, and waits for a switch to the main one", async () => {
  const link = "#" + "a1".repeat(32);
  const sent = signedIn({}, kidsMe);
  start("/account/email/verify" + link);
  expect(await screen.findByText(/^Simon's profile looks after this account's email/)).toBeTruthy();
  expect(emailLanding()).toBeNull();
  await userEvent.click(screen.getByRole("link", { name: "Switch profile" }));
  await waitFor(() => expect(at.current).toBe("/profiles"));
  // Where choosing a profile goes on to.
  expect(emailLanding()).toBe("/account/email/verify" + link);
  expect(sent.some((s) => s.route.includes("/account/email"))).toBe(false);
});

test("with no connection, a library hidden or moved is shown again as it was, says so, and isn't sent later", async () => {
  const sent = signedIn();
  const { client } = start("/account/profile");
  const shows = await screen.findByRole("switch", { name: "Show Shows" });
  const { back } = noConnection(client);
  const part = shows.closest("section")!;
  const order = () =>
    within(part)
      .getAllByRole("switch")
      .map((s) => s.getAttribute("aria-checked"));
  await userEvent.click(shows);
  expect(await within(part).findByText(UNREACHABLE)).toBeTruthy();
  expect(order()).toEqual(["true", "true"]);
  await userEvent.click(screen.getByRole("button", { name: "Move Movies down" }));
  await waitFor(() => expect(client.isMutating()).toBe(0));
  await waitFor(() =>
    expect(
      within(part)
        .getAllByRole("listitem")
        .map((li) => li.textContent),
    ).toEqual([expect.stringContaining("Movies"), expect.stringContaining("Shows")]),
  );
  await back();
  expect(sentTo(sent, `PUT /api/v1/profiles/${SIMON}/libraries`)).toHaveLength(0);
});
