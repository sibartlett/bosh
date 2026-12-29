// Adding a picture from this computer or from a link (DESIGN.md#choosing-a-collections-artwork):
// where focus is once it's there, and that only one goes at a time.
import { act, cleanup, fireEvent, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { describedAs, focused, held, paste } from "../forms/testing";
import { me, serve, start, type Route } from "../testing";
import { editFocused } from "../ui/testing";

vi.mock("hls.js", () => ({ default: class {} }));

beforeEach(() => localStorage.clear());
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

const LINK = "https://example.com/poster.png";
const refusal = { status: 400, body: { code: "invalid", message: "That isn't a picture." } };
const picture = (address: string) => ({ address, hash: address, width: 600, height: 900 });
const works = [{ work: "w1", title: "Tenet", picture: picture("/w1.jpg") }];
const side = { chosen: "automatic", automatic: picture("/auto.jpg"), works };
const artwork = () => ({ status: 200, body: { poster: side, backdrop: side } });
const boxSet = { id: "b1", name: "The Hunger Games Collection", have: 1, of: 1, parts: [], hidden: false };
const collection = {
  id: "c1",
  title: "Late Night",
  library: "l1",
  count: 1,
  for_whoever_is_looking: false,
  sort: "custom",
  made: { kind: "manual", builtin: null, home_row: null, library_row: null, kept_by: null, renamed: false, rule: null },
};

function signedIn(routes: Record<string, Route>) {
  const movies = { id: "l1", name: "Movies", kind: "movies" };
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [movies] } }),
    "GET /api/v1/libraries/l1": () => ({ status: 200, body: movies }),
    ...routes,
  });
}

/** A box set's editor, where each picture is saved as it's chosen: its Poster part. */
async function boxSetPoster(routes: Record<string, Route>) {
  const sent = signedIn({
    "GET /api/v1/box-sets/b1": () => ({ status: 200, body: boxSet }),
    "GET /api/v1/box-sets/b1/artwork": artwork,
    "PATCH /api/v1/box-sets/b1": () => ({ status: 200, body: boxSet }),
    ...routes,
  });
  start("/box-sets/b1/edit");
  const part = await screen.findByRole("region", { name: "Poster" });
  await within(part).findByRole("button", { name: /^From a link/ });
  return { part, sent };
}

/** A collection's Choose artwork, whose Save writes the choice. */
async function collectionDialog(routes: Record<string, Route>) {
  const sent = signedIn({
    "GET /api/v1/collections/c1": () => ({ status: 200, body: collection }),
    "GET /api/v1/collections/c1/works": () => ({ status: 200, body: { items: [], total: 0 } }),
    "GET /api/v1/collections/c1/artwork": artwork,
    "PATCH /api/v1/collections/c1/artwork": () => ({ status: 204 }),
    ...routes,
  });
  start("/collections/c1");
  await userEvent.click(await screen.findByRole("button", { name: "More" }));
  await userEvent.click(await screen.findByRole("button", { name: /^Choose artwork/ }));
  const part = await screen.findByRole("dialog", { name: "Choose artwork" });
  await within(part).findByRole("button", { name: /^From a link/ });
  return { part, sent };
}

const linkTile = (part: HTMLElement) => within(part).getByRole("button", { name: /^From a link/ });
const addTile = (part: HTMLElement) => within(part).getByRole("button", { name: /^Add a picture/ });
const fetchIt = (part: HTMLElement) => within(part).getByRole("button", { name: "Fetch it" });
const off = (control: HTMLElement) => control.matches(":disabled") || control.getAttribute("aria-disabled") === "true";
const upload = (part: HTMLElement) =>
  fireEvent.change(part.querySelector("input[type=file]")!, {
    target: { files: [new File(["x"], "poster.png", { type: "image/png" })] },
  });
/** Opens the field and puts a link in it. */
async function typeLink(part: HTMLElement, enter = editFocused) {
  await userEvent.click(linkTile(part));
  const field = within(part).getByLabelText("A link to the picture");
  await enter(field, LINK);
  return field;
}
/** Types a link and presses Fetch it. */
async function pressFetch(part: HTMLElement) {
  const field = await typeLink(part, paste);
  await userEvent.click(fetchIt(part));
  return field;
}
/** Adds a picture the way `route` takes it. */
const addBy = async (route: string, part: HTMLElement) =>
  route.endsWith("link") ? void (await pressFetch(part)) : void upload(part);

test.each([
  ["Enter in the field", async () => userEvent.keyboard("{Enter}")],
  ["Fetch it", async (part: HTMLElement) => userEvent.click(fetchIt(part))],
])("a picture fetched by %s gives focus to From a link, and keeps it while it's saved", async (_, go) => {
  const link = held();
  const save = held();
  const { part } = await boxSetPoster({
    "POST /api/v1/artwork/pictures/link": link.route,
    "PATCH /api/v1/box-sets/b1": save.route,
  });
  const field = await typeLink(part);
  await go(part);
  await link.answer({ status: 201, body: picture("/fetched.png") });
  await save.sent();
  expect(field.isConnected).toBe(false);
  expect(focused()).toBe(linkTile(part));
  // Off while the box set saves, but not so that a browser takes focus from it.
  expect(off(linkTile(part))).toBe(true);
  expect(linkTile(part).matches(":disabled")).toBe(false);
  await save.answer({ status: 200, body: boxSet });
  await waitFor(() => expect(off(linkTile(part))).toBe(false));
  expect(focused()).toBe(linkTile(part));
});

test("a collection's picture fetched gives focus to From a link too", async () => {
  const link = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures/link": link.route });
  await typeLink(part);
  await userEvent.keyboard("{Enter}");
  await link.answer({ status: 201, body: picture("/fetched.png") });
  expect(within(part).getByRole<HTMLInputElement>("radio", { name: "Fetched from a link, 600 × 900" }).checked).toBe(
    true,
  );
  expect(focused()).toBe(linkTile(part));
});

test("a picture fetched leaves focus where someone moved it meanwhile", async () => {
  const link = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures/link": link.route });
  await typeLink(part);
  await userEvent.keyboard("{Enter}");
  await link.sent();
  const cancel = within(part).getByRole("button", { name: "Cancel" });
  act(() => cancel.focus());
  await link.answer({ status: 201, body: picture("/fetched.png") });
  expect(await within(part).findByRole("radio", { name: "Fetched from a link, 600 × 900" })).toBeTruthy();
  expect(focused()).toBe(cancel);
});

test("a picture fetched while another window is in front keeps focus on From a link", async () => {
  const link = held();
  const save = held();
  const { part } = await boxSetPoster({
    "POST /api/v1/artwork/pictures/link": link.route,
    "PATCH /api/v1/box-sets/b1": save.route,
  });
  await typeLink(part);
  await userEvent.keyboard("{Enter}");
  await link.sent();
  // Behind another window, focus moves without a word.
  const silent = (event: Event) => event.stopImmediatePropagation();
  window.addEventListener("focusin", silent, true);
  onTestFinished(() => window.removeEventListener("focusin", silent, true));
  await link.answer({ status: 201, body: picture("/fetched.png") });
  await save.sent();
  await waitFor(() => expect(off(linkTile(part))).toBe(true));
  expect(focused()).toBe(linkTile(part));
  expect(linkTile(part).matches(":disabled")).toBe(false);
});

test("a picture fetched while Discard changes? is asked gives focus to From a link once it's answered", async () => {
  const link = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures/link": link.route });
  await userEvent.click(within(part).getByRole("radio", { name: /^Tenet/ }));
  await typeLink(part);
  await userEvent.keyboard("{Enter}");
  await link.sent();
  // Escape, in the field: focus is the field's again once it's answered.
  fireEvent(part, new Event("cancel", { cancelable: true }));
  const keep = await screen.findByRole("button", { name: "Keep editing" });
  await link.answer({ status: 201, body: picture("/fetched.png") });
  expect(focused()).toBe(keep);
  await userEvent.click(keep);
  await waitFor(() => expect(focused()).toBe(linkTile(part)));
});

test("a link refused leaves focus in its field, and the choice made before can be saved", async () => {
  const link = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures/link": link.route });
  await userEvent.click(within(part).getByRole("radio", { name: /^Tenet/ }));
  const field = await typeLink(part);
  await userEvent.keyboard("{Enter}");
  await link.sent();
  const save = within(part).getByRole("button", { name: "Save" });
  await waitFor(() => expect(off(save)).toBe(true));
  await link.answer(refusal);
  expect(await within(part).findByText("That isn't a picture.")).toBeTruthy();
  expect(focused()).toBe(field);
  await waitFor(() => expect(off(save)).toBe(false));
  expect(off(fetchIt(part))).toBe(false);
});

test("a link can't be fetched while a picture uploads", async () => {
  const sending = held();
  const { part, sent } = await collectionDialog({ "POST /api/v1/artwork/pictures": sending.route });
  const field = await typeLink(part);
  upload(part);
  await sending.sent();
  await waitFor(() => expect(off(fetchIt(part))).toBe(true));
  expect(focused()).toBe(field);
  await userEvent.keyboard("{Enter}");
  await userEvent.click(fetchIt(part));
  expect(sent.some((s) => s.route === "POST /api/v1/artwork/pictures/link")).toBe(false);
  await sending.answer({ status: 201, body: picture("/added.png") });
  await waitFor(() => expect(off(fetchIt(part))).toBe(false));
});

test.each(["box set", "collection"])("a link can't be fetched while a %s's choice saves", async (what) => {
  const save = held();
  const { part, sent } =
    what === "collection"
      ? await collectionDialog({ "PATCH /api/v1/collections/c1/artwork": save.route })
      : await boxSetPoster({ "PATCH /api/v1/box-sets/b1": save.route });
  const field = await typeLink(part);
  await userEvent.click(within(part).getByRole("radio", { name: /^Tenet/ }));
  if (what === "collection") await userEvent.click(within(part).getByRole("button", { name: "Save" }));
  await save.sent();
  await waitFor(() => expect(off(fetchIt(part))).toBe(true));
  await userEvent.click(field);
  await userEvent.keyboard("{Enter}");
  expect(sent.some((s) => s.route === "POST /api/v1/artwork/pictures/link")).toBe(false);
});

test.each([
  ["a link is fetched", "POST /api/v1/artwork/pictures/link"],
  ["a picture uploads", "POST /api/v1/artwork/pictures"],
])("a collection's choice waits while %s, on either tab", async (_, route) => {
  const adding = held();
  const { part, sent } = await collectionDialog({ [route]: adding.route });
  // Something else is chosen already, so there's a choice to save.
  await userEvent.click(within(part).getByRole("radio", { name: /^Tenet/ }));
  const save = within(part).getByRole("button", { name: "Save" });
  expect(off(save)).toBe(false);
  await addBy(route, part);
  await adding.sent();
  await waitFor(() => expect(off(save)).toBe(true));
  expect(off(addTile(part))).toBe(true);
  expect(off(linkTile(part))).toBe(true);
  for (const radio of within(part).getAllByRole("radio")) expect(off(radio)).toBe(true);
  await userEvent.click(within(part).getByRole("tab", { name: "Backdrop" }));
  expect(off(addTile(part))).toBe(true);
  await userEvent.click(save);
  expect(sent.some((s) => s.route === "PATCH /api/v1/collections/c1/artwork")).toBe(false);
  await adding.answer({ status: 201, body: picture("/new.png") });
  await waitFor(() => expect(off(save)).toBe(false));
  await userEvent.click(save);
  await waitFor(() =>
    expect(sent.find((s) => s.route === "PATCH /api/v1/collections/c1/artwork")?.body).toEqual({
      poster: { kind: "picture", picture: "/new.png", ...(route.endsWith("link") && { link: true }) },
    }),
  );
});

test("while a box set's poster is added, its backdrop and who sees it wait", async () => {
  const link = held();
  const { part, sent } = await boxSetPoster({ "POST /api/v1/artwork/pictures/link": link.route });
  await typeLink(part);
  await userEvent.keyboard("{Enter}");
  await link.sent();
  const backdrop = screen.getByRole("region", { name: "Backdrop" });
  const show = screen.getByRole("switch", { name: "Show this box set" });
  await waitFor(() => expect(off(show)).toBe(true));
  expect(off(addTile(backdrop))).toBe(true);
  for (const radio of within(backdrop).getAllByRole("radio")) expect(off(radio)).toBe(true);
  await link.answer({ status: 201, body: picture("/fetched.png") });
  await waitFor(() => expect(off(show)).toBe(false));
  expect(off(addTile(backdrop))).toBe(false);
  expect(sent.filter((s) => s.route.startsWith("PATCH")).map((s) => s.body)).toEqual([
    { poster: { kind: "picture", picture: "/fetched.png", link: true } },
  ]);
});

test("a picture fetched doesn't bring back someone who has scrolled the dialog away from its field", async () => {
  const link = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures/link": link.route });
  const field = (await typeLink(part)).closest(".art-link")!;
  await userEvent.keyboard("{Enter}");
  await link.sent();
  // Under the dialog's own foot, though still within the window.
  vi.stubGlobal("innerHeight", 1400);
  vi.spyOn(part, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 250, 700, 900));
  vi.spyOn(field, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 1250, 700, 100));
  const focus = vi.spyOn(linkTile(part), "focus");
  await link.answer({ status: 201, body: picture("/fetched.png") });
  expect(focus).toHaveBeenCalledWith({ preventScroll: true });
});

/** What the page's quiet regions say: in the dialog, or on the page. */
const said = (part: HTMLElement) =>
  within(part)
    .queryAllByRole("status")
    .map((region) => region.textContent);

test("a link refused after pressing Fetch it takes focus to its field, once it says what's wrong", async () => {
  const link = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures/link": link.route });
  const field = await pressFetch(part);
  let described = "";
  field.addEventListener("focus", () => (described = describedAs()));
  await link.answer(refusal);
  expect(focused()).toBe(field);
  expect(field.getAttribute("aria-invalid")).toBe("true");
  expect(described).toBe("That isn't a picture.");
});

test("a link refused leaves focus where someone moved it meanwhile", async () => {
  const link = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures/link": link.route });
  await pressFetch(part);
  await link.sent();
  const cancel = within(part).getByRole("button", { name: "Cancel" });
  act(() => cancel.focus());
  await link.answer(refusal);
  expect(await within(part).findByText("That isn't a picture.")).toBeTruthy();
  expect(focused()).toBe(cancel);
});

test("a link refused while Discard changes? is asked takes focus to its field once it's answered", async () => {
  const link = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures/link": link.route });
  await userEvent.click(within(part).getByRole("radio", { name: /^Tenet/ }));
  const field = await pressFetch(part);
  await link.sent();
  fireEvent(part, new Event("cancel", { cancelable: true }));
  const keep = await screen.findByRole("button", { name: "Keep editing" });
  await link.answer(refusal);
  expect(focused()).toBe(keep);
  await userEvent.click(keep);
  await waitFor(() => expect(focused()).toBe(field));
});

test.each([
  ["fetched", "POST /api/v1/artwork/pictures/link", "Fetched. It’s chosen; Save to use it."],
  ["uploaded", "POST /api/v1/artwork/pictures", "Added. It’s chosen; Save to use it."],
])("Choose artwork says that a picture %s is chosen", async (_, route, words) => {
  const { part } = await collectionDialog({ [route]: () => ({ status: 201, body: picture("/new.png") }) });
  // Said from a region that's there before it has words.
  expect(said(part)).toEqual([""]);
  await addBy(route, part);
  await waitFor(() => expect(said(part)).toEqual([words]));
});

test("a picture that comes while Discard changes? is asked is said once it's answered", async () => {
  const adding = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures": adding.route });
  upload(part);
  await adding.sent();
  await waitFor(() => expect(off(addTile(part))).toBe(true));
  await userEvent.click(within(part).getByRole("button", { name: "Cancel" }));
  const keep = await screen.findByRole("button", { name: "Keep editing" });
  // Nothing under the question is heard, so nothing may be put there yet.
  const early: string[] = [];
  const region = within(part).getByRole("status");
  const watch = new MutationObserver(() => {
    if (keep.isConnected && region.textContent) early.push(region.textContent);
  });
  watch.observe(region, { childList: true, characterData: true, subtree: true });
  await adding.answer({ status: 201, body: picture("/new.png") });
  // A frame, as words are put there in one.
  await act(async () => void (await new Promise((done) => requestAnimationFrame(done))));
  expect(early).toEqual([]);
  await userEvent.click(keep);
  await waitFor(() => expect(said(part)).toEqual(["Added. It’s chosen; Save to use it."]));
  watch.disconnect();
});

test("a picture that's the one shown already is said to be, as there's nothing to save", async () => {
  const own = { ...side, chosen: "own", own: picture("/mine.png") };
  const { part } = await collectionDialog({
    "GET /api/v1/collections/c1/artwork": () => ({ status: 200, body: { poster: own, backdrop: side } }),
    "POST /api/v1/artwork/pictures": () => ({ status: 201, body: picture("/mine.png") }),
  });
  upload(part);
  await waitFor(() => expect(said(part)).toEqual(["Added. It’s chosen, as it was before."]));
  expect(off(within(part).getByRole("button", { name: "Save" }))).toBe(true);
});

test("a box set's editor says a picture came and is being saved, then that it's saved", async () => {
  const save = held();
  const { part } = await boxSetPoster({
    "POST /api/v1/artwork/pictures": () => ({ status: 201, body: picture("/new.png") }),
    "PATCH /api/v1/box-sets/b1": save.route,
  });
  upload(part);
  await save.sent();
  await waitFor(() => expect(said(document.body)).toContain("Added. It’s chosen, and being saved."));
  await save.answer({ status: 200, body: boxSet });
  await waitFor(() => expect(said(document.body)).toContain("Poster saved."));
});

test("while a poster is on its way, the Backdrop tab says what it waits for", async () => {
  const adding = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures": adding.route });
  upload(part);
  await adding.sent();
  // Its own tile has the spinner.
  await waitFor(() => expect(addTile(part).getAttribute("aria-busy")).toBe("true"));
  expect(addTile(part).textContent).not.toContain("Waiting");
  await userEvent.click(within(part).getByRole("tab", { name: "Backdrop" }));
  expect(addTile(part).textContent).toContain("Waiting for the poster you’re adding");
  await adding.answer({ status: 201, body: picture("/new.png") });
  await waitFor(() => expect(addTile(part).textContent).toContain("From this computer"));
});

test("closing Choose artwork while a picture is on its way asks first", async () => {
  const adding = held();
  const { part } = await collectionDialog({ "POST /api/v1/artwork/pictures": adding.route });
  upload(part);
  await adding.sent();
  await waitFor(() => expect(off(addTile(part))).toBe(true));
  await userEvent.click(within(part).getByRole("button", { name: "Cancel" }));
  await userEvent.click(await screen.findByRole("button", { name: "Keep editing" }));
  await adding.answer(refusal);
  // Refused, there's nothing to lose.
  await waitFor(() => expect(off(addTile(part))).toBe(false));
  await userEvent.click(within(part).getByRole("button", { name: "Cancel" }));
  await waitFor(() => expect(part.isConnected).toBe(false));
});

test("the same picture added twice has one tile, chosen, that says how it came last", async () => {
  const { part } = await collectionDialog({
    "POST /api/v1/artwork/pictures": () => ({ status: 201, body: picture("/same.png") }),
    "POST /api/v1/artwork/pictures/link": () => ({ status: 201, body: picture("/same.png") }),
  });
  upload(part);
  await within(part).findByRole("radio", { name: "Added from this computer, 600 × 900" });
  await userEvent.click(within(part).getByRole("radio", { name: /^Tenet/ }));
  await pressFetch(part);
  const tile = await within(part).findByRole<HTMLInputElement>("radio", { name: "Fetched from a link, 600 × 900" });
  expect(tile.checked).toBe(true);
  // Automatic, Tenet and the one added.
  expect(within(part).getAllByRole("radio")).toHaveLength(3);
});

test("a refused picture's error goes as another is added, whichever way", async () => {
  const link = held();
  const { part } = await collectionDialog({
    "POST /api/v1/artwork/pictures": () => refusal,
    "POST /api/v1/artwork/pictures/link": link.route,
  });
  upload(part);
  expect(await within(part).findByText("That isn't a picture.")).toBeTruthy();
  const field = await pressFetch(part);
  await link.sent();
  await waitFor(() => expect(within(part).queryByText("That isn't a picture.")).toBeNull());
  await link.answer(refusal);
  expect(field.getAttribute("aria-invalid")).toBe("true");
  upload(part);
  await waitFor(() => expect(field.getAttribute("aria-invalid")).toBeNull());
});
