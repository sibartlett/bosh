// A second quick press, or a key still held, as what the first pressed goes
// (DESIGN.md#focus-and-keyboard, "Pressed twice"). A browser's own part (a
// held Enter pressing a button again) is only as jsdom and user-event have it.
import userEvent from "@testing-library/user-event";
import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { useEffect, useRef, useState } from "react";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { SEEN_MS, startPresses, stopPresses } from "./pressedTwice";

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
function repeat() {
  const on = document.activeElement!;
  if (fireEvent.keyDown(on, { key: "Enter", repeat: true })) fireEvent.click(on);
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

test("a controller's press, which has no key, is a press as a key's is", () => {
  render(<List />);
  screen.getByText("Heat").focus();
  const press = () => fireEvent(document.activeElement!, new MouseEvent("click", { bubbles: true, cancelable: true }));
  press();
  now += 100;
  press();
  expect(left()).toEqual(["Ronin", "Alien", "Jaws"]);
  now += SEEN_MS;
  press();
  expect(left()).toEqual(["Alien", "Jaws"]);
});

test("a second quick click is ignored on what slid under the pointer, not on something else pointed at", async () => {
  render(<List />);
  const click = (name: string, clientY: number) =>
    fireEvent.click(screen.getByText(name), { detail: 1, clientX: 5, clientY });
  // Each row 40 px tall, from the list as it is now.
  vi.spyOn(Element.prototype, "getBoundingClientRect").mockImplementation(function (this: Element) {
    const at = [...document.querySelectorAll("button")].indexOf(this as HTMLButtonElement);
    return new DOMRect(0, at * 40, 100, 40);
  });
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
