// Which profile the app opened offline is for (specs/web.md#offline-downloads):
// the one last used in this browser, noted as each comes into use.
import { act, cleanup, render, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { useContext } from "react";
import { MemoryRouter } from "react-router";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetTakenUp, SWITCHED } from "../askedAs";
import { OfflineSwitch } from "../offline/OfflinePage";
import { GoOffline } from "../offline/reach";
import { forgetDoorShown } from "../signin/Door";
import { t } from "../i18n";
import { at, kid, me, serve, settled, start, twoTabs, type Handler } from "../testing";
import {
  forgetCollecting,
  readHere,
  removeHere,
  seeHere,
  showNoOthers,
  signedInHere,
  startCollecting,
  useHere,
} from "./collector";
import { lastHere, noteLastHere } from "./device";
import { forgetStored, keptDownload, stored, storeKept } from "./testing";

vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual<typeof import("./kept")>()));

const pick = (who: typeof me, more: object = {}) => ({
  id: who.profile.id,
  name: who.profile.name,
  main: who === me,
  pin_needed: false,
  current: false,
  ...more,
});

beforeEach(() => {
  localStorage.clear();
  forgetDoorShown();
  forgetStored();
  forgetCollecting();
  forgetTakenUp();
  storeKept(keptDownload());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

/** Sam's account, of two profiles, its session on `session.who`: null, no one's. */
function server(session: { who: typeof me | null }, more: Record<string, Handler> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () =>
      session.who
        ? { status: 200, body: session.who }
        : { status: 401, body: { code: "unauthorized", message: "Sign in first." } },
    "GET /api/v1/server": () => ({ status: 200, body: { version: "1", api_versions: ["v1"], name: null } }),
    "GET /api/v1/account/profiles": () => ({
      status: 200,
      body: [me, kid].map((who) => pick(who, { current: who.profile.id === session.who?.profile.id })),
    }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
    "POST /api/v1/auth/sign-in": () => {
      session.who = me;
      return { status: 200, body: me };
    },
    "POST /api/v1/auth/switch": (body) => {
      session.who = (body as { profile: string }).profile === "kid" ? kid : me;
      return { status: 200, body: session.who };
    },
    ...more,
  });
}

const inUse = (who: typeof me) => screen.findByRole("button", { name: `User menu for ${who.profile.name}` });

async function signIn() {
  await userEvent.type(await screen.findByLabelText("Sign-in name"), "Sam");
  await userEvent.type(screen.getByLabelText("Password"), "correct horse");
  await userEvent.click(screen.getByRole("button", { name: "Sign in" }));
}

/** The app opened again in this browser with no server. */
async function openedOffline() {
  cleanup();
  serve({ "GET /api/v1/server": () => ({ status: 502, raw: "" }) });
  render(
    <QueryClientProvider client={new QueryClient()}>
      <MemoryRouter>
        <OfflineSwitch initial>{null}</OfflineSwitch>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  await screen.findByRole("heading", { level: 1, name: "Downloads" });
  await waitFor(() =>
    expect(screen.queryByText("Nothing downloaded yet.") ?? screen.queryByText("Heat")).not.toBeNull(),
  );
  return screen.queryByText("Heat") ? "Heat" : "nothing";
}

test("switching in the user menu notes the profile switched to, and switching back the first again", async () => {
  server({ who: me });
  start("/");
  const user = userEvent.setup();
  await user.click(await inUse(me));
  expect(lastHere()?.profile).toBe("p");
  await user.click(await screen.findByRole("button", { name: "Switch to Kid" }));
  await user.click(await inUse(kid));
  expect(lastHere()).toMatchObject({ account: "a", profile: "kid" });
  await user.click(await screen.findByRole("button", { name: "Switch to Sam" }));
  await inUse(me);
  expect(lastHere()?.profile).toBe("p");
});

test("opened offline after a switch, it's for the profile switched to, though it has no downloads", async () => {
  server({ who: me });
  start("/profiles");
  await userEvent.click(await screen.findByRole("button", { name: /^Kid/ }));
  await inUse(kid);
  expect(await openedOffline()).toBe("nothing");
});

test("the profile already in use, chosen at Who's watching?, is noted", async () => {
  noteLastHere({ account: "a", profile: "kid", owner: null, signedIn: true });
  server({ who: me });
  start("/profiles");
  await userEvent.click(await screen.findByRole("button", { name: /^Sam/ }));
  await inUse(me);
  expect(lastHere()?.profile).toBe("p");
  expect(await openedOffline()).toBe("Heat");
});

test("a profile switched to in another tab, and one the app opens again as, are noted", async () => {
  server({ who: me });
  const tabs = twoTabs();
  const { client } = start("/");
  await inUse(me);
  await tabs.switchTo(kid, client);
  expect(lastHere()?.profile).toBe("kid");
  cleanup();
  tabs.session.who = me;
  start("/");
  await inUse(me);
  expect(lastHere()?.profile).toBe("p");
});

test("a page yet to hear of another tab's switch doesn't note its own profile again", async () => {
  server({ who: me });
  const { client } = start("/");
  await inUse(me);
  await settled(client);
  // The other tab's.
  noteLastHere({ account: "a", profile: "kid", owner: null, signedIn: true });
  act(() => at.navigate("/profiles"));
  await screen.findByRole("heading", { name: t("profiles:who.title") });
  act(() => at.navigate("/"));
  await inUse(me);
  expect(lastHere()?.profile).toBe("kid");
});

test("signing in with no one chosen yet keeps the account's last, and is no one's where it has none", async () => {
  const session: { who: typeof me | null } = { who: null };
  server(session);
  const choosing = () => screen.findByRole("heading", { name: t("profiles:who.title") });
  start("/sign-in");
  await signIn();
  await choosing();
  expect(lastHere()).toMatchObject({ account: "a", profile: null, signedIn: true });
  expect(await openedOffline()).toBe("nothing");
  cleanup();
  noteLastHere({ account: "a", profile: "kid", owner: null, signedIn: true });
  session.who = null;
  server(session);
  start("/sign-in");
  await signIn();
  await choosing();
  expect(lastHere()?.profile).toBe("kid");
});

test("signing in where another tab signed out, no one is noted until one is chosen", async () => {
  const session: { who: typeof me | null } = { who: me };
  server(session);
  const { client } = start("/");
  await inUse(me);
  // The other tab's.
  session.who = null;
  noteLastHere(null);
  await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  await signIn();
  await screen.findByRole("heading", { name: t("profiles:who.title") });
  expect(lastHere()).toMatchObject({ account: "a", profile: null });
});

test("an account with one profile is noted as it signs in, with nothing to choose", async () => {
  server({ who: null }, { "GET /api/v1/account/profiles": () => ({ status: 200, body: [pick(me)] }) });
  start("/sign-in");
  await signIn();
  await inUse(me);
  expect(lastHere()?.profile).toBe("p");
});

test("the list drawn follows the profile in use, going offline and coming back", async () => {
  server({ who: me });
  const tabs = twoTabs();
  const { client } = start("/");
  await inUse(me);
  seeHere([keptDownload()]);
  await tabs.switchTo(kid, client);
  let drawn = false;
  const watching = new MutationObserver(() => (drawn ||= !!screen.queryByText("Heat")));
  watching.observe(document.body, { childList: true, subtree: true });
  expect(await openedOffline()).toBe("nothing");
  watching.disconnect();
  expect(drawn).toBe(false);

  // Opened offline as one, the server then answers as another.
  forgetTakenUp();
  seeHere([keptDownload()]);
  signedInHere(kid as never);
  expect(renderHook(useHere).result.current.kept).toEqual([]);
});

test("offline, the page says nothing of other profiles' downloads, and Remove all leaves them", async () => {
  const GB = 1e9;
  const estimate = async () => ({ quota: 60 * GB, usage: 20 * GB });
  vi.stubGlobal("navigator", { ...navigator, onLine: true, storage: { estimate } });
  storeKept(
    keptDownload({ bytes: 2 * GB, chunkBytes: 2 * GB }),
    keptDownload({ id: "d2", work: "w2", title: "Ronin", bytes: GB, chunkBytes: GB }),
    keptDownload({ id: "k1", profile: "kid", work: "w3", title: "Up", bytes: 15 * GB, chunkBytes: 15 * GB }),
  );
  noteLastHere({ account: "a", profile: "p", owner: null, signedIn: true });
  expect(await openedOffline()).toBe("Heat");
  const bar = await screen.findByRole("img", { name: /free$/, hidden: true });
  expect(bar.getAttribute("aria-label")).toBe("3.0\u00a0GB used by your downloads, 40.0\u00a0GB free");
  // Its own against what's free, which is as it was.
  expect([...bar.children].map((part) => parseFloat((part as HTMLElement).style.width))).toEqual([
    expect.closeTo((3 / 43) * 100),
  ]);
  const panel = bar.closest("details")!;
  expect(within(panel).getByText("used by your downloads").textContent).toBe("3.0\u00a0GB used by your downloads");
  expect(within(panel).queryByText(/profiles|Yours|18|15/)).toBeNull();

  await userEvent.click(screen.getByRole("button", { name: "Remove all from this device" }));
  const dialog = await screen.findByRole("dialog", { name: "Remove all 2 downloads from this device?" });
  expect(within(dialog).getByText(/^That frees 3\.0 GB\./)).toBeTruthy();
  await userEvent.click(within(dialog).getByRole("button", { name: "Remove 2 downloads" }));
  await screen.findByText("Nothing downloaded yet.");
  expect(stored.kept.get("k1")?.state).toBe("on_device");
});

test("a list being read as the profile is switched is read afresh", async () => {
  const reading = readHere("p", "a");
  showNoOthers("kid");
  await reading;
  expect(renderHook(useHere).result.current.kept).toEqual([]);
});

/** The app, gone offline in place as `p`'s page loses Bosh, `me` in its cache. */
async function lost(answers: Record<string, Handler> = {}) {
  function Whole() {
    const goOffline = useContext(GoOffline);
    return <button onClick={() => goOffline?.("p")}>Bosh is gone</button>;
  }
  serve({ "GET /api/v1/server": () => ({ status: 502, raw: "" }), ...answers });
  const client = new QueryClient();
  client.setQueryData(["me"], me);
  client.setQueryData(["home"], { rows: [] });
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <OfflineSwitch initial={false}>
          <Whole />
        </OfflineSwitch>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  await userEvent.click(screen.getByRole("button", { name: "Bosh is gone" }));
  return client;
}

test("a tab yet to hear of a switch in another goes offline as the profile switched to", async () => {
  // The other tab's.
  noteLastHere({ account: "a", profile: "kid", owner: null, signedIn: true });
  seeHere([keptDownload()]);
  let answers = false;
  const client = await lost({
    "GET /api/v1/server": () => (answers ? { status: 200, body: { version: "1" } } : { status: 502, raw: "" }),
    "GET /api/v1/me": () => ({ status: 401, body: { code: "unauthorized", message: "Sign in first." } }),
  });
  expect(await screen.findByText("Nothing downloaded yet.")).toBeTruthy();
  expect(screen.queryByText("Heat")).toBeNull();
  // The session over by the time Bosh is back, the tab starts afresh.
  answers = true;
  act(() => void window.dispatchEvent(new Event("online")));
  await screen.findByRole("button", { name: "Bosh is gone" });
  expect(client.getQueryData(["home"])).toBeUndefined();
});

test("a tab yet to hear of a sign-out in another reads the list afresh", async () => {
  // Gone from storage, and still read here.
  forgetStored();
  seeHere([keptDownload()]);
  let drawn = false;
  const watching = new MutationObserver(() => (drawn ||= !!screen.queryByText("Heat")));
  watching.observe(document.body, { childList: true, subtree: true });
  await lost();
  await screen.findByText("Nothing downloaded yet.");
  watching.disconnect();
  expect(drawn).toBe(false);
});

test("a removal under way as another tab switches profile leaves the list to the one switched to", async () => {
  const session = { who: me };
  storeKept(keptDownload({ id: "d2", work: "w2" }));
  server(session, {
    "DELETE /api/v1/conversions/d1": () => {
      session.who = kid;
      showNoOthers("kid");
      return { status: 409, body: { code: SWITCHED, message: "" } };
    },
  });
  await readHere("p", "a");
  await removeHere(keptDownload(), true, "p");
  expect(renderHook(useHere).result.current.kept).toEqual([]);
});

test("a profile in use here is noted again after another tab signed out and in, choosing no one", async () => {
  server({ who: me });
  const { client } = start("/");
  await inUse(me);
  // The other tab's.
  noteLastHere({ account: "a", profile: null, owner: null, signedIn: true });
  await act(() => client.invalidateQueries({ queryKey: ["me"] }));
  expect(lastHere()?.profile).toBe("p");
});

test("the browser's question about storage, answered once offline, leaves the list be", async () => {
  let answer = (_: boolean) => {};
  const storage = { persist: () => new Promise<boolean>((done) => (answer = done)) };
  vi.stubGlobal("navigator", { ...navigator, onLine: true, storage });
  server({ who: me });
  startCollecting(me as never)();
  await readHere("p", "a");
  answer(true);
  await new Promise((later) => setTimeout(later));
  expect(renderHook(useHere).result.current.kept).toHaveLength(1);
});
