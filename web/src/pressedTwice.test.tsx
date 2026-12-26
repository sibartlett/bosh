// A second quick press, or a key still held, as what the first pressed goes
// (DESIGN.md#focus-and-keyboard, "Pressed twice"). A browser's own part (a
// held Enter pressing a button again) is only as jsdom and user-event have it.
import userEvent from "@testing-library/user-event";
import { act, cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useEffect, useRef, useState, type FormEvent } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { SEEN_MS, startPresses, stopPresses } from "./pressedTwice";
import { padClick, padPress } from "./shell/tv";

let now = 1000;
beforeEach(() => {
  now = 1000;
  vi.spyOn(performance, "now").mockImplementation(() => now);
  startPresses();
});
afterEach(() => {
  cleanup();
  stopPresses();
  vi.restoreAllMocks();
});

/** A list whose rows go as they're pressed, focus moving to the next one's button. */
function List({ onPress }: { onPress?: (name: string) => void }) {
  const [rows, setRows] = useState(["Heat", "Ronin", "Alien", "Jaws"]);
  const list = useRef<HTMLUListElement>(null);
  const moved = useRef(false);
  useEffect(() => {
    if (moved.current) list.current?.querySelector("button")?.focus();
    moved.current = false;
  }, [rows]);
  return (
    <ul ref={list}>
      {rows.map((name) => (
        <li key={name}>
          <button
            onClick={() => {
              onPress?.(name);
              moved.current = true;
              setRows((was) => was.filter((n) => n !== name));
            }}
          >
            {name}
          </button>
        </li>
      ))}
    </ul>
  );
}
/** A held key's next repeat, which presses a button as a browser has it: user-event never says one is a repeat. */
function repeat(repeat = true) {
  const on = document.activeElement!;
  if (fireEvent.keyDown(on, { key: "Enter", repeat })) fireEvent.click(on);
}
const left = () => screen.getAllByRole("button").map((b) => b.textContent);

test.each(["{Enter}", " "])(
  "a second quick press of %j isn't one of the next row's button, and the next is",
  async (key) => {
    render(<List />);
    screen.getByText("Heat").focus();
    await userEvent.keyboard(key);
    expect(document.activeElement?.textContent).toBe("Ronin");
    now += SEEN_MS - 1;
    await userEvent.keyboard(key);
    expect(left()).toEqual(["Ronin", "Alien", "Jaws"]);
    // An ignored press doesn't make the wait longer.
    now += 1;
    await userEvent.keyboard(key);
    expect(left()).toEqual(["Alien", "Jaws"]);
  },
);

test("a list cleared at a steady pace hears every press", async () => {
  render(<List />);
  screen.getByText("Heat").focus();
  for (const rows of [3, 2, 1]) {
    await userEvent.keyboard("{Enter}");
    expect(left()).toHaveLength(rows);
    now += SEEN_MS;
  }
});

test("a key still held presses nothing more, however long, and a press of its own does", async () => {
  render(<List />);
  screen.getByText("Heat").focus();
  const user = userEvent.setup();
  await user.keyboard("{Enter>}");
  for (const after of [400, 30, 30, 5000]) {
    now += after;
    repeat();
  }
  expect(left()).toEqual(["Ronin", "Alien", "Jaws"]);
  await user.keyboard("{/Enter}{Enter}");
  expect(left()).toEqual(["Alien", "Jaws"]);
});

test("an ignored press held on is ignored till it's let go", async () => {
  render(<List />);
  screen.getByText("Heat").focus();
  const user = userEvent.setup();
  await user.keyboard("{Enter}");
  now += 100;
  await user.keyboard("{Enter>}");
  now += 1000;
  repeat();
  expect(left()).toEqual(["Ronin", "Alien", "Jaws"]);
});

test("someone who moves on by the arrows or Tab is heard at once", async () => {
  render(<List />);
  screen.getByText("Heat").focus();
  await userEvent.keyboard("{Enter}");
  await userEvent.keyboard("{Tab}{Enter}");
  expect(left()).toEqual(["Ronin", "Jaws"]);
});

test("a key held on a button that stays presses it again, as a stepper's is, but not once it has gone off", () => {
  const pressed = vi.fn();
  const { rerender } = render(<button onClick={pressed}>More</button>);
  const more = screen.getByRole("button");
  more.focus();
  const hold = (repeat = true) => fireEvent.keyDown(more, { key: "Enter", repeat });
  expect(hold(false)).toBe(true);
  expect(hold()).toBe(true);
  // Its change is on the way, then refused.
  rerender(<button aria-disabled>More</button>);
  expect(hold()).toBe(true);
  return Promise.resolve().then(() => {
    rerender(<button>More</button>);
    expect(hold()).toBe(false);
    fireEvent.keyUp(more, { key: "Enter" });
    expect(hold(false)).toBe(true);
  });
});

test("a key held as focus moves to something else doesn't press that, though what it pressed stays", async () => {
  function Asks() {
    const [asking, setAsking] = useState(false);
    const yes = useRef<HTMLButtonElement>(null);
    useEffect(() => yes.current?.focus(), [asking]);
    return (
      <>
        <button onClick={() => setAsking(true)}>Remove</button>
        {asking && <button ref={yes}>Yes</button>}
      </>
    );
  }
  render(<Asks />);
  screen.getByText("Remove").focus();
  await userEvent.keyboard("{Enter>}");
  const yes = screen.getByText("Yes");
  expect(document.activeElement).toBe(yes);
  expect(fireEvent.keyDown(yes, { key: "Enter", repeat: true })).toBe(false);
});

test("a key held that some remotes send as pressed anew each time presses nothing more", async () => {
  render(<List />);
  screen.getByText("Heat").focus();
  // An arrow was heard let go, so OK would be.
  await userEvent.keyboard("{ArrowDown}");
  repeat(false);
  for (let i = 0; i < 4; i++) {
    now += 300;
    repeat(false);
  }
  expect(left()).toEqual(["Ronin", "Alien", "Jaws"]);
  // One never let go isn't lost for good.
  now += 1000;
  repeat(false);
  expect(left()).toEqual(["Alien", "Jaws"]);
});

test("moving away and back while a press is answered doesn't lose what it was for", async () => {
  function Slow() {
    const [there, setThere] = useState(true);
    const next = useRef<HTMLButtonElement>(null);
    useEffect(() => {
      if (!there && document.activeElement === document.body) next.current?.focus();
    }, [there]);
    return (
      <>
        <button ref={next}>Trash</button>
        {there && <button>Cancel</button>}
        <button onClick={() => setThere(false)}>Answer</button>
      </>
    );
  }
  render(<Slow />);
  const cancel = screen.getByText("Cancel");
  const trash = screen.getByText("Trash");
  const answered = () => act(() => screen.getByText("Answer").click());
  const press = () => fireEvent.keyDown(document.activeElement!, { key: "Enter" });
  cancel.focus();
  await userEvent.keyboard("{Enter}{Shift>}{Tab}{/Shift}{Tab}");
  expect(document.activeElement).toBe(cancel);
  answered();
  expect(document.activeElement).toBe(trash);
  expect(press()).toBe(false);
});

test("a key that was already down as the page could first hear it presses nothing, and types on", async () => {
  render(<List />);
  screen.getByText("Heat").focus();
  repeat();
  fireEvent(window, new FocusEvent("blur"));
  repeat();
  expect(left()).toHaveLength(4);
  render(<textarea aria-label="Notes" />);
  expect(fireEvent.keyDown(screen.getByLabelText("Notes"), { key: "Enter", repeat: true })).toBe(true);
});

/** Two buttons, the first with focus, that a test takes away itself. */
function pair() {
  const both = [document.createElement("button"), document.createElement("button")] as const;
  render(<div />).container.append(...both);
  both[0].focus();
  return both;
}

test("an arrow that went nowhere doesn't make the page's own move someone's", async () => {
  const [cancel, trash] = pair();
  await userEvent.keyboard("{Enter}{ArrowDown}");
  // Focus first, then the button goes, as `handOn` does it.
  trash.focus();
  cancel.remove();
  expect(fireEvent.keyDown(trash, { key: "Enter" })).toBe(false);
});

test("a held Space let go doesn't press what focus moved to", () => {
  const [cancel, trash] = pair();
  fireEvent.keyDown(cancel, { key: " " });
  cancel.remove();
  trash.focus();
  now += 500;
  expect(fireEvent.keyDown(trash, { key: " ", repeat: true })).toBe(false);
  expect(fireEvent.keyUp(trash, { key: " " })).toBe(false);
});

test("someone who has moved on is heard as what they pressed goes", async () => {
  function Slow() {
    const [there, setThere] = useState(true);
    return (
      <>
        {there && <button>Cancel</button>}
        <button>Other</button>
        <button onClick={() => setThere(false)}>Answer</button>
      </>
    );
  }
  render(<Slow />);
  screen.getByText("Cancel").focus();
  await userEvent.keyboard("{Enter}{Tab}");
  act(() => screen.getByText("Answer").click());
  expect(fireEvent.keyDown(screen.getByText("Other"), { key: "Enter" })).toBe(true);
});

test("coming back to the window starts no wait", async () => {
  render(<List />);
  screen.getByText("Heat").focus();
  await userEvent.keyboard("{Enter}");
  now += 60_000;
  fireEvent(window, new FocusEvent("blur"));
  fireEvent.focusIn(document.activeElement!);
  await userEvent.keyboard("{Enter}");
  expect(left()).toEqual(["Alien", "Jaws"]);
});

test("a link's click by a key is a key's, where the browser counts it (Firefox)", async () => {
  const deleted = vi.fn();
  function Links() {
    const [there, setThere] = useState(true);
    const next = useRef<HTMLButtonElement>(null);
    useEffect(() => next.current?.focus(), [there]);
    return there ? (
      <a
        href="#here"
        onClick={(event) => {
          event.preventDefault();
          setThere(false);
        }}
      >
        Link
      </a>
    ) : (
      <button ref={next} onClick={deleted}>
        Delete
      </button>
    );
  }
  render(<Links />);
  const link = screen.getByText("Link");
  link.focus();
  fireEvent.keyDown(link, { key: "Enter" });
  fireEvent.click(link, { detail: 1 });
  fireEvent.keyUp(document.activeElement!, { key: "Enter" });
  await userEvent.keyboard("{Enter}");
  expect(deleted).not.toHaveBeenCalled();
});

test("a second quick Enter doesn't send the form whose field took focus", async () => {
  const sent = vi.fn((event: FormEvent) => event.preventDefault());
  function Renames() {
    const [naming, setNaming] = useState(false);
    const field = useRef<HTMLInputElement>(null);
    useEffect(() => field.current?.focus(), [naming]);
    return naming ? (
      <form onSubmit={sent}>
        <input ref={field} aria-label="Name" />
      </form>
    ) : (
      <button onClick={() => setNaming(true)}>Rename</button>
    );
  }
  render(<Renames />);
  screen.getByText("Rename").focus();
  await userEvent.keyboard("{Enter}{Enter}");
  expect(sent).not.toHaveBeenCalled();
  await userEvent.keyboard("Den{Enter}");
  expect(sent).toHaveBeenCalledOnce();
});

test("a controller's press, which has no key, is a press as a key's is", () => {
  render(<List />);
  screen.getByText("Heat").focus();
  const press = () => act(() => padClick(document.activeElement as HTMLElement));
  press();
  now += 100;
  press();
  expect(left()).toEqual(["Ronin", "Alien", "Jaws"]);
  now += SEEN_MS;
  press();
  expect(left()).toEqual(["Alien", "Jaws"]);
});

test("an arrow of a controller's, which is never let go, doesn't make the page's own move someone's", async () => {
  const [cancel, trash] = pair();
  padClick(cancel);
  padPress("ArrowDown");
  await new Promise((done) => setTimeout(done));
  trash.focus();
  cancel.remove();
  const pressed = vi.fn();
  trash.onclick = pressed;
  padClick(trash);
  expect(pressed).not.toHaveBeenCalled();
});

test("what the page focuses and presses itself, as Moving in opens its folders, is pressed", () => {
  const [fix, folders] = pair();
  const opened = vi.fn();
  folders.onclick = opened;
  fireEvent.keyDown(fix, { key: "Enter" });
  fix.remove();
  folders.focus();
  folders.click();
  expect(opened).toHaveBeenCalledOnce();
});

test("a press with no key heard, as a screen reader's, waits for nothing long gone", async () => {
  const [cancel, trash] = pair();
  padClick(cancel);
  cancel.remove();
  await Promise.resolve();
  now += 60_000;
  const pressed = vi.fn();
  trash.onclick = pressed;
  trash.focus();
  padClick(trash);
  expect(pressed).toHaveBeenCalledOnce();
});

test("a label pressed twice doesn't tick what slides under it", () => {
  function Ticks() {
    const [rows, setRows] = useState(["Heat", "Ronin", "Alien"]);
    return rows.map((name) => (
      <label key={name}>
        <input type="checkbox" onChange={() => setRows((was) => was.filter((n) => n !== name))} />
        {name}
      </label>
    ));
  }
  render(<Ticks />);
  fireEvent.click(screen.getByText("Heat"), { detail: 1, clientX: 5, clientY: 20 });
  fireEvent.click(screen.getByText("Ronin"), { detail: 1, clientX: 5, clientY: 20 });
  expect(screen.getAllByRole("checkbox")).toHaveLength(2);
});

test("a second quick click is ignored on what slid under the pointer, not on something else pointed at", async () => {
  render(<List />);
  const click = (name: string, clientY: number) =>
    fireEvent.click(screen.getByText(name), { detail: 1, clientX: 5, clientY });
  click("Heat", 20);
  now += 100;
  click("Ronin", 22);
  expect(left()).toEqual(["Ronin", "Alien", "Jaws"]);
  click("Alien", 60);
  expect(left()).toEqual(["Ronin", "Jaws"]);
  // Pressing it gives it focus first, which isn't the page moving on.
  await Promise.resolve();
  now += SEEN_MS;
  screen.getByText("Jaws").focus();
  click("Jaws", 62);
  expect(left()).toEqual(["Ronin"]);
});

test("the page's own click isn't a press, and typing goes on", async () => {
  const saved = vi.fn();
  function Adds() {
    const [adding, setAdding] = useState(false);
    const field = useRef<HTMLInputElement>(null);
    useEffect(() => {
      field.current?.focus();
      if (adding) document.getElementById("hidden")?.click();
    }, [adding]);
    return (
      <>
        {adding ? <input ref={field} aria-label="Name" /> : <button onClick={() => setAdding(true)}>Add</button>}
        <button id="hidden" onClick={saved}>
          Hidden
        </button>
      </>
    );
  }
  render(<Adds />);
  screen.getByText("Add").focus();
  await userEvent.keyboard("{Enter}");
  expect(saved).toHaveBeenCalledOnce();
  await userEvent.keyboard("a b");
  expect(screen.getByRole<HTMLInputElement>("textbox").value).toBe("a b");
});

test("a second quick click that strays is ignored on one wide enough to be under both", () => {
  render(<List />);
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockReturnValue(new DOMRect(0, 0, 300, 40));
  fireEvent.click(screen.getByText("Heat"), { detail: 1, clientX: 100, clientY: 20 });
  fireEvent.click(screen.getByText("Ronin"), { detail: 1, clientX: 140, clientY: 20 });
  expect(left()).toEqual(["Ronin", "Alien", "Jaws"]);
});

test("another page's button is pressed as soon as it's there", async () => {
  const played = vi.fn();
  function Pages() {
    const [open, setOpen] = useState(false);
    const play = useRef<HTMLButtonElement>(null);
    useEffect(() => play.current?.focus(), [open]);
    const go = () => {
      history.pushState(null, "", "/works/1");
      setOpen(true);
    };
    return open ? (
      <button key="play" ref={play} onClick={played}>
        Play
      </button>
    ) : (
      <button key="open" onClick={go}>
        Open
      </button>
    );
  }
  render(<Pages />);
  screen.getByText("Open").focus();
  await userEvent.keyboard("{Enter}");
  await userEvent.keyboard("{Enter}");
  expect(played).toHaveBeenCalledOnce();
  history.replaceState(null, "", "/");
});
