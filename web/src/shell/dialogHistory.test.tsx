// The browser's Back with a dialog open, over jsdom's own history: what
// the tab holds as well as what the page shows.
import { act, cleanup, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useState } from "react";
import { BrowserRouter, Link, useLocation, useNavigate, useSearchParams } from "react-router";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { useLeaving } from "../collections/leaving";
import { Button, Dialog, DialogCancel } from "../ui";
import { useModal } from "../ui/Dialog";
import { routerWindow } from "./dialogHistory";

// The history is read once, before any test: a tab that begins here.
routerWindow();
const began = history.state as unknown;

/** The tab is on the entry a dialog adds. */
const onDialogs = () => Boolean((history.state as { dialog?: boolean } | null)?.dialog);
/** Goes `times` through the history at once, until the first of them lands. */
const go = (delta: number, times = 1) =>
  act(async () => {
    const landed = new Promise((resolve) => addEventListener("popstate", resolve, { once: true }));
    for (let i = 0; i < times; i++) history.go(delta);
    await landed;
  });
const back = () => go(-1);
const dialogs = () => screen.queryAllByRole("dialog").map((d) => d.querySelector("h2")?.textContent ?? "");
const at = () => screen.getByTestId("at").textContent;

/** Settled: the page at `path`, `open` dialogs over it, and the entry there only for them. */
async function settled(path: string, ...open: string[]) {
  await waitFor(() => {
    expect(at()).toBe(path);
    expect(dialogs()).toEqual(open);
    expect(onDialogs()).toBe(open.length > 0);
    expect(location.pathname + location.search).toBe(path);
  });
}

function Asked({ onClose }: { onClose: () => void }) {
  const modal = useModal({ onClose });
  return (
    <dialog {...modal}>
      <h2>Over it</h2>
    </dialog>
  );
}

function Page({ saving, addressed }: { saving?: boolean; addressed?: boolean }) {
  const [open, setOpen] = useState(false);
  const [over, setOver] = useState(false);
  const navigate = useNavigate();
  const [, setSearch] = useSearchParams();
  return (
    <>
      <button type="button" onClick={() => setOpen(true)}>
        Edit
      </button>
      <Dialog open={open} onClose={() => setOpen(false)} title="Edit it" editor={{ saving }} addressed={addressed}>
        <label>
          Name <input />
        </label>
        <Link to="/elsewhere">Elsewhere</Link>
        <DialogCancel>Cancel</DialogCancel>
        <Button onClick={() => setOver(true)}>Ask</Button>
        <Button onClick={() => setSearch({ kept: "1" }, { replace: true })}>Keep in the address</Button>
        <Button
          onClick={() => {
            void navigate("/saved");
            setOpen(false);
          }}
        >
          Save
        </Button>
        {over && <Asked onClose={() => setOver(false)} />}
      </Dialog>
    </>
  );
}

/** A page that asks before changes on it are dropped, with a dialog of its own. */
function Editor() {
  const [name, setName] = useState("");
  const [open, setOpen] = useState(false);
  const navigate = useNavigate();
  return (
    <>
      <label>
        Title <input value={name} onChange={(event) => setName(event.target.value)} />
      </label>
      <button type="button" onClick={() => setOpen(true)}>
        Artwork
      </button>
      <button type="button" onClick={() => void navigate("/saved", { replace: true })}>
        Save
      </button>
      <Link to="/page" data-discards="">
        Cancel
      </Link>
      <Dialog open={open} onClose={() => setOpen(false)} title="Artwork">
        <DialogCancel>Close</DialogCancel>
      </Dialog>
      {useLeaving(name !== "", "It isn't saved.", "/page")}
    </>
  );
}

function At(props: { saving?: boolean; addressed?: boolean }) {
  const { pathname, search } = useLocation();
  return (
    <>
      <p data-testid="at">{pathname + search}</p>
      {pathname === "/page" ? (
        <Page {...props} />
      ) : pathname === "/editor" ? (
        <Editor />
      ) : (
        <Link to="/page">The page</Link>
      )}
      <Link to="/editor">The editor</Link>
    </>
  );
}

/** /before, then the page `link` goes to. */
async function goneTo(link: string, props: { saving?: boolean; addressed?: boolean } = {}) {
  render(
    <BrowserRouter window={routerWindow()}>
      <At {...props} />
    </BrowserRouter>,
  );
  await userEvent.click(screen.getByRole("link", { name: link }));
}

/** /before, then /page, with its dialog open. */
async function opened(props?: { saving?: boolean; addressed?: boolean }) {
  await goneTo("The page", props);
  await userEvent.click(screen.getByRole("button", { name: "Edit" }));
}

beforeEach(() => routerWindow().history.pushState(null, "", "/before"));
afterEach(async () => {
  cleanup();
  await waitFor(() => expect(onDialogs()).toBe(false));
});

test("Back closes an unchanged dialog and stays on the page; the next one leaves it", async () => {
  await opened();
  await settled("/page", "Edit it");
  await back();
  await settled("/page");
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Edit" }));
  await back();
  await settled("/before");
});

test("Back asks before changes are dropped, and Back on the question keeps them", async () => {
  await opened();
  await userEvent.type(screen.getByLabelText("Name"), "Robin");
  await back();
  await settled("/page", "Edit it", "Discard changes?");
  await back();
  await settled("/page", "Edit it");
  expect(screen.getByLabelText<HTMLInputElement>("Name").value).toBe("Robin");
  await back();
  await settled("/page", "Edit it", "Discard changes?");
  await userEvent.click(screen.getByRole("button", { name: "Discard changes" }));
  await settled("/page");
  await back();
  await settled("/before");
});

test("two quick Backs on changes never leave the page", async () => {
  await opened();
  await userEvent.type(screen.getByLabelText("Name"), "Robin");
  await go(-1, 2);
  await waitFor(() => expect(dialogs()).toContain("Discard changes?"));
  await settled("/page", ...dialogs());
  expect(screen.getByLabelText<HTMLInputElement>("Name").value).toBe("Robin");
});

test("Back waits while a dialog saves", async () => {
  await opened({ saving: true });
  await back();
  await settled("/page", "Edit it");
});

test("a dialog closed another way leaves Back as it was, and Forward finds nothing", async () => {
  await opened();
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await settled("/page");
  const length = history.length;
  // Again and again, it's the same one entry.
  await userEvent.click(screen.getByRole("button", { name: "Edit" }));
  await settled("/page", "Edit it");
  expect(history.length).toBe(length);
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await settled("/page");
  await go(1);
  await settled("/page");
  await back();
  await settled("/before");
});

test("Forward past the page, onto the entry of a dialog long closed, goes to the page", async () => {
  await opened();
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await settled("/page");
  await back();
  await settled("/before");
  await go(2);
  await settled("/page");
  await back();
  await settled("/before");
});

test("a dialog still open after a step that never lands keeps Back", async () => {
  await opened({ saving: true });
  const lost = vi.spyOn(history, "go").mockImplementationOnce(() => undefined);
  history.back();
  await waitFor(() => expect(lost).toHaveBeenCalledWith(1));
  lost.mockRestore();
  await waitFor(() => expect(onDialogs()).toBe(true), { timeout: 5000 });
  await settled("/page", "Edit it");
  await back();
  await settled("/page", "Edit it");
}, 10_000);

test("a state that can't be kept is the caller's error", () => {
  expect(() => routerWindow().history.pushState({ f: () => undefined }, "", "/elsewhere")).toThrow(/clone/);
  expect(routerWindow().location.pathname).toBe("/before");
});

test("a Back that overtakes the app's own leaves nothing behind for the next dialog", async () => {
  await opened();
  // The person's Back lands with the step off the dialog's entry, as one move.
  const go = history.go.bind(history);
  const spy = vi.spyOn(history, "go").mockImplementationOnce(() => go(-2));
  act(() => routerWindow().history.go(-1));
  await settled("/before");
  spy.mockRestore();
  await userEvent.click(screen.getByRole("link", { name: "The page" }));
  await userEvent.click(screen.getByRole("button", { name: "Edit" }));
  await settled("/page", "Edit it");
  const moves = vi.spyOn(history, "go");
  await userEvent.click(screen.getByRole("button", { name: "Cancel" }));
  await settled("/page");
  // Only off the dialog's entry.
  expect(moves.mock.calls).toEqual([[-1]]);
  moves.mockRestore();
});

test("of a dialog over a dialog, each Back closes one", async () => {
  await opened();
  await userEvent.click(screen.getByRole("button", { name: "Ask" }));
  await settled("/page", "Edit it", "Over it");
  await back();
  await settled("/page", "Edit it");
  await back();
  await settled("/page");
  await back();
  await settled("/before");
});

test("a link in a dialog asks first, then goes where it goes, and Back comes back to the page", async () => {
  await opened();
  await userEvent.type(screen.getByLabelText("Name"), "Robin");
  await userEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
  await settled("/page", "Edit it", "Discard changes?");
  await userEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  await settled("/page", "Edit it");
  await userEvent.click(screen.getByRole("link", { name: "Elsewhere" }));
  await userEvent.click(await screen.findByRole("button", { name: "Discard changes" }));
  await settled("/elsewhere");
  await back();
  await settled("/page");
  await back();
  await settled("/before");
});

test("a save that goes on to another page leaves one entry for each page", async () => {
  await opened();
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  await settled("/saved");
  await back();
  await settled("/page");
  await back();
  await settled("/before");
  await go(1);
  await settled("/page");
  await go(1);
  await settled("/saved");
});

test("what a page puts in its address with a dialog open is there once it closes", async () => {
  await opened();
  await userEvent.click(screen.getByRole("button", { name: "Keep in the address" }));
  await waitFor(() => expect(at()).toBe("/page?kept=1"));
  await back();
  await settled("/page?kept=1");
  await back();
  await settled("/before");
});

test("a dialog its page's address opens leaves Back to the page", async () => {
  await opened({ addressed: true });
  expect(dialogs()).toEqual(["Edit it"]);
  expect(onDialogs()).toBe(false);
  await back();
  await settled("/before");
});

/** /before, then the page that asks, with `typed` in its field. */
async function editing(typed = "Late Night") {
  await goneTo("The editor");
  await userEvent.type(title(), typed);
}
const title = () => screen.getByLabelText<HTMLInputElement>("Title");
const leaving = "Leave without saving?";
const press = (name: string) => userEvent.click(screen.getByRole("button", { name }));

test("Back on a page with changes asks: staying keeps them and focus, leaving goes where Back would have", async () => {
  await editing();
  await waitFor(() => expect(onDialogs()).toBe(true));
  for (const stay of [() => press("Cancel"), back]) {
    await back();
    await settled("/editor", leaving);
    await stay();
    await waitFor(() => expect(dialogs()).toEqual([]));
    expect(title().value).toBe("Late Night");
    expect(document.activeElement).toBe(title());
    // Held again.
    await waitFor(() => expect(onDialogs()).toBe(true));
  }
  await back();
  await settled("/editor", leaving);
  await press("Leave without saving");
  await settled("/before");
  // Forward finds the page as new, and Back leaves it at once.
  await go(1);
  await settled("/editor");
  expect(title().value).toBe("");
  await back();
  await settled("/before");
});

test("Back over several pages at once asks, and leaving goes as far", async () => {
  await goneTo("The page");
  await userEvent.click(screen.getByRole("link", { name: "The editor" }));
  await userEvent.type(title(), "Late Night");
  await waitFor(() => expect(onDialogs()).toBe(true));
  // Off the entry on top, past /page, to /before.
  await go(-3);
  await settled("/editor", leaving);
  expect(title().value).toBe("Late Night");
  await press("Leave without saving");
  await settled("/before");
});

test("the page a tab begins at is marked, for a load after it, with a key of its own", () => {
  expect(began).toEqual({ first: true, key: expect.stringMatching(/./) as string });
});

test("the mark stays when a page changes its address with a dialog open, for a load just then", async () => {
  routerWindow().history.pushState({ first: true }, "", "/page");
  render(
    <BrowserRouter window={routerWindow()}>
      <At />
    </BrowserRouter>,
  );
  await userEvent.click(screen.getByRole("button", { name: "Edit" }));
  await waitFor(() => expect(onDialogs()).toBe(true));
  await userEvent.click(screen.getByRole("button", { name: "Keep in the address" }));
  await waitFor(() => expect(location.search).toBe("?kept=1"));
  expect(onDialogs()).toBe(true);
  expect(history.state).toMatchObject({ first: true });
});

test("in a tab that began at the page, leaving by Back takes the page's own way back", async () => {
  routerWindow().history.pushState({ first: true }, "", "/editor");
  render(
    <BrowserRouter window={routerWindow()}>
      <At />
    </BrowserRouter>,
  );
  await userEvent.type(title(), "Late Night");
  await waitFor(() => expect(onDialogs()).toBe(true));
  await back();
  await settled("/editor", leaving);
  await press("Leave without saving");
  await settled("/page");
});

test("two quick Backs never leave a page with changes", async () => {
  await editing();
  await waitFor(() => expect(onDialogs()).toBe(true));
  await go(-1, 2);
  await waitFor(() => expect(onDialogs()).toBe(true));
  expect(at()).toBe("/editor");
  expect(title().value).toBe("Late Night");
});

test("Back closes a dialog over a page with changes first, then asks about the page", async () => {
  await editing();
  await press("Artwork");
  await settled("/editor", "Artwork");
  await back();
  await waitFor(() => expect(dialogs()).toEqual([]));
  await waitFor(() => expect(onDialogs()).toBe(true));
  await back();
  await settled("/editor", leaving);
  await press("Leave without saving");
  await settled("/before");
});

test("a page with its changes undone, saved or dropped by Cancel leaves Back as it was", async () => {
  await editing("a");
  await waitFor(() => expect(onDialogs()).toBe(true));
  await userEvent.type(title(), "{Backspace}");
  await settled("/editor");
  await back();
  await settled("/before");

  // Saved, onto the page in its place.
  await userEvent.click(screen.getByRole("link", { name: "The editor" }));
  await userEvent.type(title(), "Late Night");
  await press("Save");
  await settled("/saved");
  await back();
  await settled("/before");

  // Cancel is a link: the editor is behind it, as new.
  await userEvent.click(screen.getByRole("link", { name: "The editor" }));
  await userEvent.type(title(), "Late Night");
  await userEvent.click(screen.getByRole("link", { name: "Cancel" }));
  await settled("/page");
  await back();
  await settled("/editor");
  expect(title().value).toBe("");
  await back();
  await settled("/before");
});
