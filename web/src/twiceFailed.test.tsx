// A change shown ahead of its answer, made again before the first is
// answered, and both refused: what shows is what the server last said, not
// what the first had shown, though nothing can be read again yet
// (specs/web.md#when-things-go-wrong).
import { act, cleanup, fireEvent, renderHook, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { QueryClientProvider } from "@tanstack/react-query";
import type { ReactNode } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "./ahead";
import { newQueryClient } from "./queries";
import { useAutoplay } from "./queue/Autoplay";
import { forgetShellShown } from "./shell/Shell";
import { me, serve, start, type Route } from "./testing";

await Promise.all([pages.settings(), pages.live()]);

beforeEach(() => void vi.stubGlobal("scrollTo", vi.fn()));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

const who = { ...me, profile: { ...me.profile, main: true } };
const library = (id: string, name: string) => ({ id, name, kind: "movies", hidden: false });
const provider = (id: string, name: string) => ({
  id,
  name,
  integration: "xtream",
  tuner: false,
  position: 1,
  connection_limit: null,
  own_limit: 2,
  in_use: [],
  reserve: 0,
  sort_groups: false,
  refresh_hours: 24,
  large: false,
  choosing: false,
  new_groups: 0,
  subscription: "active",
  refreshed: null,
  refresh_error: null,
  channels: 412,
  groups: 18,
});
const guide = (id: string, name: string) => ({
  id,
  name,
  integration: "xmltv",
  position: 1,
  refresh_hours: 24,
  refreshed: null,
  refresh_error: null,
  channels: 4,
  coming_up: true,
  used_by: 4,
});
const group = (id: string, name: string) => ({
  id,
  name,
  region: null,
  renamed: false,
  hidden: false,
  is_new: false,
  start_here: false,
  channels: 12,
  providers: ["n1"],
  admin_position: null,
});
const collection = (id: string, title: string) => ({
  id,
  title,
  library: "n1",
  count: 2,
  for_whoever_is_looking: false,
  sort: "custom",
  made: { kind: "manual", builtin: null, home_row: 1, library_row: null, kept_by: null, renamed: false, rule: null },
});

const three = <T,>(make: (id: string, name: string) => T) => [
  make("n1", "One"),
  make("n2", "Two"),
  make("n3", "Three"),
];

interface List {
  list: string;
  path: string;
  read: string;
  save: string;
  key: string[];
  items: { id: string }[];
  /** Moved with the arrows; else, as they're off while one is saved, dragged. */
  arrows?: boolean;
  more?: Record<string, Route>;
}

const answers =
  (body: unknown): Route =>
  () => ({ status: 200, body });
const lists: List[] = [
  {
    list: "a profile's libraries",
    path: "/account/profile",
    read: "GET /api/v1/libraries",
    save: "PUT /api/v1/profiles/p/libraries",
    key: ["libraries"],
    items: three(library),
    arrows: true,
    more: {
      "GET /api/v1/profiles/p": answers({ ...who.profile, account: "a", subtitles: "foreign", has_pin: false }),
      "GET /api/v1/account/profiles": answers([]),
    },
  },
  {
    list: "Home's rows",
    path: "/rows/home",
    read: "GET /api/v1/rows/home",
    save: "PUT /api/v1/rows/home",
    key: ["rows", "home", ""],
    items: three(collection),
    arrows: true,
    more: { "GET /api/v1/libraries/n1/collections": answers({ items: [] }) },
  },
  {
    list: "Live TV's providers",
    path: "/settings/live-tv",
    read: "GET /api/v1/live/providers",
    save: "PUT /api/v1/live/providers/order",
    key: ["live", "providers"],
    items: three(provider),
  },
  {
    list: "Live TV's guides",
    path: "/settings/live-tv/guides",
    read: "GET /api/v1/live/guides",
    save: "PUT /api/v1/live/guides/order",
    key: ["live", "guides"],
    items: three(guide),
  },
  {
    list: "Live TV's groups",
    path: "/settings/live-tv/groups",
    read: "GET /api/v1/live/admin/groups",
    save: "PUT /api/v1/live/admin/groups/order",
    key: ["live", "admin-groups"],
    items: three(group),
    more: { "GET /api/v1/live/providers": answers({ items: [provider("n1", "One")] }) },
  },
];

/** The list's page, its first item moved down twice, each save answered as the test says. */
async function movedTwice(row: List) {
  const saves: { made: () => void; refused: () => void }[] = [];
  let read = true;
  const never = new Promise<never>(() => {});
  serve({
    "GET /api/v1/auth/setup": answers({ needed: false }),
    "GET /api/v1/me": answers(who),
    "GET /api/v1/libraries": answers({ items: [library("n1", "One")] }),
    "GET /api/v1/connections": answers({ items: [] }),
    "GET /api/v1/live/providers": answers({ items: [] }),
    "GET /api/v1/live/groups": answers({ items: [] }),
    ...row.more,
    [row.read]: () => (read ? { status: 200, body: { items: row.items } } : never),
    [row.save]: () =>
      new Promise((done) =>
        saves.push({
          made: () => done({ status: 200, body: { items: [] } }),
          refused: () => done({ status: 503, body: { code: "busy", message: "Not now." } }),
        }),
      ),
  });
  const { client } = start(row.path);
  const down = await screen.findByRole("button", { name: "Move One down" });
  read = false;
  const ids = () => client.getQueryData<{ items: { id: string }[] }>(row.key)!.items.map(({ id }) => id);
  const move = async (to: string) => {
    if (row.arrows) return void (await userEvent.click(down));
    const item = (name: string) => screen.getByRole("button", { name: `Move ${name} down` }).closest("li")!;
    const grip = item("One").querySelector("[draggable=true]")!;
    fireEvent.dragStart(grip, { dataTransfer: { setData: () => undefined } });
    fireEvent.dragOver(item(to));
    fireEvent.drop(item(to));
  };
  await move("Two");
  await waitFor(() => expect(ids()).toEqual(["n2", "n1", "n3"]));
  await move("Three");
  await waitFor(() => expect(ids()).toEqual(["n2", "n3", "n1"]));
  await waitFor(() => expect(saves).toHaveLength(1));
  /** Answers the save sent, the next going only then; what shows once it has. */
  const answer = async (n: number, how: "made" | "refused") => {
    await waitFor(() => expect(saves).toHaveLength(n + 1));
    await act(async () => saves[n]![how]());
  };
  return { answer, ids };
}

test.each(lists)("$list, moved twice and both refused, go back to the order the server has", async (row) => {
  const { answer, ids } = await movedTwice(row);
  await answer(0, "refused");
  // The second is still being saved: it shows.
  await waitFor(() => expect(ids()).toEqual(["n2", "n3", "n1"]));
  await answer(1, "refused");
  await waitFor(() => expect(ids()).toEqual(["n1", "n2", "n3"]));
});

test.each(lists)("$list, moved twice and only the second refused, go back to the first's order", async (row) => {
  const { answer, ids } = await movedTwice(row);
  await answer(0, "made");
  await answer(1, "refused");
  await waitFor(() => expect(ids()).toEqual(["n2", "n1", "n3"]));
});

test("Autoplay turned off and on again, both refused, stays as the server has it", async () => {
  for (const was of [true, false]) {
    const saves: (() => void)[] = [];
    serve({
      "GET /api/v1/me": () => new Promise<never>(() => {}),
      "PATCH /api/v1/profiles/p": () =>
        new Promise((done) => saves.push(() => done({ status: 503, body: { code: "busy", message: "Not now." } }))),
    });
    const client = newQueryClient();
    client.setQueryData(["me"], { ...who, profile: { ...who.profile, playing: { autoplay: was } } });
    const { result } = renderHook(() => useAutoplay(), {
      wrapper: ({ children }: { children: ReactNode }) => (
        <QueryClientProvider client={client}>{children}</QueryClientProvider>
      ),
    });
    const set = (on: boolean) => act(async () => void result.current.set(on).catch(() => undefined));
    await set(!was);
    await set(was);
    await set(!was);
    await waitFor(() => expect(result.current.on).toBe(!was));
    for (const n of [0, 1, 2]) {
      await waitFor(() => expect(saves).toHaveLength(n + 1));
      await act(async () => saves[n]!());
    }
    await waitFor(() => expect(result.current).toMatchObject({ on: was, saving: false }));
    cleanup();
  }
});
