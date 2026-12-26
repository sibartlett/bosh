// The web client's follow-ups to #42, #60 and #61: the logo drawn with the
// tokens, Settings' boundary left behind on moving on, the one folder
// picker, and a page that couldn't be brought up to date.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "./ahead";
import { Failure } from "./api";
import { forgetShellShown } from "./shell";
import { at, me, serve, start } from "./testing";
import { withFirst } from "./library";
import { FolderPicker, Logo, Stale } from "./ui";

// The pages' code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await Promise.all([pages.settings(), pages.account()]);

// Areas that fail, beside ones that don't.
vi.mock("./settings/PlaybackArea", () => ({
  PlaybackArea: () => {
    throw new Error("Playback broke.");
  },
}));
const notice = vi.hoisted(() => ({ fails: false }));
vi.mock("./settings/DnsNotice", () => ({
  DnsNotice: () => {
    if (notice.fails) throw new Error("The notice broke.");
    return null;
  },
}));
vi.mock("./account/SessionsArea", () => ({
  SessionsArea: () => {
    throw new Error("Sessions broke.");
  },
}));

beforeEach(() => {
  forgetShellShown();
  localStorage.clear();
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  vi.restoreAllMocks();
});

function signedIn() {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: { ...me, profile: { ...me.profile, main: true } } }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/home": () => ({ status: 200, body: { rows: [] } }),
  });
}

test("the logo is drawn in the page in the tokens' colors, so a pinned Appearance reaches it", async () => {
  signedIn();
  start("/");
  const home = await screen.findByRole("link", { name: "Bosh Home" });
  const logo = home.querySelector("svg");
  expect(logo?.getAttribute("aria-hidden")).toBe("true");
  expect(home.querySelector("img")).toBeNull();
  expect(logo?.querySelector(".fill-brand")).toBeTruthy();
  expect(logo?.querySelector(".fill-ink")).toBeTruthy();
  // No colors of its own, nor a rule of its own for dark.
  expect(logo?.innerHTML).not.toMatch(/#[0-9a-f]{6}|prefers-color-scheme/i);
});

test("the logo alone is named", () => {
  render(<Logo label="Bosh" />);
  expect(screen.getByRole("img", { name: "Bosh" })).toBeTruthy();
});

test.each([
  ["Settings", "/settings/playback", "Server"],
  ["Account", "/account/sessions", "Quick Connect"],
])("%s: a failure is left behind on moving to another area, and its list stays as it is", async (page, path, other) => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  signedIn();
  const user = userEvent.setup();
  start(path);
  expect((await screen.findByRole("alert")).textContent).toContain(`Something went wrong showing ${page}.`);
  const list = screen.getByRole("navigation", { name: page });
  await user.click(within(list).getByRole("link", { name: other }));
  expect(await screen.findByRole("heading", { level: 1, name: other })).toBeTruthy();
  expect(screen.queryByText(/Something went wrong/)).toBeNull();
  expect(screen.getByRole("navigation", { name: page })).toBe(list);
});

test("a failure around Settings' pages is left behind on moving to another too", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  signedIn();
  notice.fails = true;
  start("/settings/server");
  expect((await screen.findByRole("alert")).textContent).toContain("Something went wrong showing Settings.");
  notice.fails = false;
  act(() => at.navigate("/settings/network"));
  expect(await screen.findByRole("heading", { level: 1, name: "Network" })).toBeTruthy();
  expect(screen.queryByText(/Something went wrong/)).toBeNull();
});

test.each([
  ["Settings", "/settings/Users", "Users"],
  ["Account", "/account/Profile/Appearance", "Appearance"],
  ["Account", "/account/profile/nope", null],
])("%s: at %s the list marks the page open, if any", async (page, path, current) => {
  signedIn();
  start(path);
  const list = await screen.findByRole("navigation", { name: page });
  expect(list.querySelector("[aria-current]")?.textContent ?? null).toBe(current);
  expect(list.dataset.tv).toBe("list");
});

function picker(node: React.ReactNode) {
  const folders: Record<string, unknown> = {
    "": { path: null, parent: null, more: false, items: [{ name: "media", path: "/media" }] },
    "/media": { path: "/media", parent: null, more: false, items: [{ name: "locked", path: "/media/locked" }] },
  };
  serve({
    "GET /api/v1/folders": (_, url) => {
      const path = url.searchParams.get("path") ?? "";
      return folders[path]
        ? { status: 200, body: folders[path] }
        : { status: 403, body: { code: "forbidden", message: "It can't be read." } };
    },
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  const wrap = (inner: React.ReactNode) => <QueryClientProvider client={client}>{inner}</QueryClientProvider>;
  const view = render(wrap(node));
  return { rerender: (next: React.ReactNode) => view.rerender(wrap(next)) };
}

test("the folder picker is closed until asked, then goes in and back, and chooses where it is", async () => {
  const chosen = vi.fn();
  const user = userEvent.setup();
  picker(<FolderPicker onChoose={chosen} />);
  const open = screen.getByRole("button", { name: "Choose folder…" });
  expect(open.getAttribute("aria-expanded")).toBe("false");
  expect(screen.queryByRole("region")).toBeNull();
  // It shows no choice of its own unless it holds one.
  expect(screen.queryByText("No folder chosen")).toBeNull();
  await user.click(open);
  expect(open.getAttribute("aria-expanded")).toBe("true");
  const region = screen.getByRole("region", { name: "Choose a folder" });
  expect(open.getAttribute("aria-controls")).toBe(region.id);
  expect(document.activeElement).toBe(region);
  await user.click(await screen.findByRole("button", { name: "media" }));
  await user.click(await screen.findByRole("button", { name: "locked" }));
  expect(await screen.findByText("It can't be read.")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Go back" }));
  await user.click(await screen.findByRole("button", { name: "Use this folder" }));
  expect(chosen).toHaveBeenCalledWith("/media");
  // Choosing closes it, and focus goes back to the button.
  expect(screen.queryByRole("region")).toBeNull();
  expect(document.activeElement).toBe(open);
  expect(open.getAttribute("aria-expanded")).toBe("false");
});

test("Cancel and Esc close the folder picker without a choice", async () => {
  const chosen = vi.fn();
  const cancelled = vi.fn();
  const user = userEvent.setup();
  picker(<FolderPicker onChoose={chosen} onCancel={cancelled} label="Add a folder" />);
  const open = screen.getByRole("button", { name: "Choose folder…" });
  await user.click(open);
  await user.click(
    within(screen.getByRole("region", { name: "Add a folder" })).getByRole("button", { name: "Cancel" }),
  );
  expect(screen.queryByRole("region")).toBeNull();
  expect(document.activeElement).toBe(open);
  await user.click(open);
  // Focus stays in the picker as it moves, so Esc still closes it.
  await user.click(await screen.findByRole("button", { name: "media" }));
  await screen.findByRole("button", { name: "locked" });
  expect(document.activeElement).toBe(screen.getByRole("region", { name: "Add a folder" }));
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("region")).toBeNull();
  expect(document.activeElement).toBe(open);
  expect(cancelled).toHaveBeenCalledTimes(2);
  expect(chosen).not.toHaveBeenCalled();
});

test("a folder picker holding the choice shows it, Change… for one made, and why it was refused", async () => {
  const { rerender } = picker(
    <FolderPicker onChoose={() => {}} chosen={null} error="It isn't a folder this server can read." />,
  );
  expect(screen.getByText("No folder chosen")).toBeTruthy();
  const button = screen.getByRole("button", { name: "Choose folder…" });
  expect(screen.getByRole("alert").textContent).toBe("It isn't a folder this server can read.");
  expect(button.getAttribute("aria-describedby")).toContain(screen.getByRole("alert").id);
  rerender(<FolderPicker onChoose={() => {}} chosen="/media/Movies" />);
  expect(screen.getByText("/media/Movies")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Change…" })).toBeTruthy();
  expect(screen.queryByRole("alert")).toBeNull();
});

test("a folder picker that sends its choice says so in a region that's already there", () => {
  const { rerender } = picker(<FolderPicker onChoose={() => {}} busy={false} />);
  const status = screen.getByRole("status");
  expect(status.textContent).toBe("");
  rerender(<FolderPicker onChoose={() => {}} busy="Adding…" />);
  expect(screen.getByRole("status")).toBe(status);
  expect(status.textContent).toBe("Adding…");
  expect(screen.getByRole("button", { name: "Choose folder…" }).getAttribute("aria-disabled")).toBe("true");
});

test("a page that couldn't be brought up to date says so quietly, with Retry", async () => {
  const retry = vi.fn();
  const { rerender } = render(<Stale error={new Failure(500, "The catalog broke.")} retry={retry} />);
  const notice = screen.getByRole("status");
  expect(notice.textContent).toContain("This page couldn't be brought up to date.");
  expect(notice.textContent).toContain("The catalog broke.");
  await userEvent.click(screen.getByRole("button", { name: "Retry" }));
  expect(retry).toHaveBeenCalled();
  // Out of reach is the server bar's to say; nothing failed is nothing.
  // The region stays in the page, empty, so what fills it is heard.
  rerender(<Stale error={new Failure(0, "Can't reach the server.")} retry={retry} />);
  expect(screen.getByRole("status").textContent).toBe("");
  rerender(<Stale error={null} retry={retry} />);
  expect(screen.getByRole("status").textContent).toBe("");
  rerender(<Stale error={new Failure(500, "Again.")} retry={retry} />);
  expect(screen.getByRole("status").textContent).toContain("Again.");
  expect(screen.getAllByRole("status")).toHaveLength(1);
});

test("the first page put in place keeps what it pushed out, and where it ended, when more pages follow", () => {
  const page = (ids: string[], next: string | null) => ({
    total: 9,
    start: 0,
    next,
    items: ids.map((id) => ({
      id,
      kind: "movie",
      title: id,
      year: null,
      copies: 1,
      available: true,
      origin: "provider",
      ids: [],
      watched: false,
      listable: true,
    })),
  });
  const old = page(["a1", "a2", "a3"], "a3");
  const after = page(["a4", "a5"], null);
  const now = page(["n1", "a1", "a2"], "a2");
  // Alone, it's as it is now.
  expect(withFirst(now, [old])).toBe(now);
  const merged = withFirst(now, [old, after]);
  expect(merged.items.map((w) => w.id)).toEqual(["n1", "a1", "a2", "a3"]);
  expect(merged.next).toBe("a3");
  // Asked again, it stays the same size.
  expect(withFirst(now, [merged, after]).items.map((w) => w.id)).toEqual(["n1", "a1", "a2", "a3"]);
  // One gone from before the last work they share is gone at once.
  expect(withFirst(page(["n1", "a2", "a3"], "a3"), [old, after]).items.map((w) => w.id)).toEqual(["n1", "a2", "a3"]);
});
