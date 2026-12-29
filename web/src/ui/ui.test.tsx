import { editFocused } from "./testing";
import { useOpened } from "./useOpened";
import { useModal } from "./Dialog";
import { act, cleanup, fireEvent, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { useEffect, useRef, useState } from "react";
import { padPress, stopTv, turnOnTv } from "../shell/tv";
import { afterEach, expect, onTestFinished, test, vi } from "vitest";
import {
  AskFirst,
  Badge,
  BareButton,
  Button,
  Choice,
  Dialog,
  DialogFoot,
  DialogSave,
  EmptyState,
  Field,
  IconButton,
  LoadBoundary,
  Menu,
  MenuButton,
  Notice,
  NumberStepper,
  Problem,
  ServerBar,
  Skeleton,
  Spinner,
  Switch,
} from ".";

afterEach(cleanup);

type OffProps = { onClick: () => void; disabled: boolean };

test("a busy button says what it's doing, and can't be pressed again", async () => {
  const press = vi.fn();
  const { rerender } = render(
    <Button kind="primary" onClick={press}>
      Sign in
    </Button>,
  );
  const button = screen.getByRole("button", { name: "Sign in" });
  expect(button.getAttribute("type")).toBe("button");
  await userEvent.click(button);
  expect(press).toHaveBeenCalledTimes(1);

  rerender(
    <Button kind="primary" onClick={press} busy="Signing in…">
      Sign in
    </Button>,
  );
  const busy = screen.getByRole("button", { name: "Signing in…" });
  expect(busy.getAttribute("aria-busy")).toBe("true");
  expect(busy.getAttribute("aria-disabled")).toBe("true");
  await userEvent.click(busy);
  expect(press).toHaveBeenCalledTimes(1);
  expect(busy.querySelector("[data-spinner]")).toBeTruthy();
});

test("an icon button is named, and titled the same", () => {
  render(<IconButton icon="close" label="Remove from Continue Watching" />);
  const button = screen.getByRole("button", { name: "Remove from Continue Watching" });
  expect(button.getAttribute("title")).toBe("Remove from Continue Watching");
  expect(button.querySelector("svg")?.getAttribute("aria-hidden")).toBe("true");
});

test.each([
  ["drawn by its page", (props: OffProps) => <BareButton {...props}>Go</BareButton>],
  ["holding an icon", (props: OffProps) => <IconButton icon="up" label="Go" {...props} />],
  [
    "a switch",
    ({ onClick, ...props }: OffProps) => <Switch label="Go" checked={false} onChange={onClick} {...props} />,
  ],
])("a button that goes off keeps the focus it has until it moves on: %s", async (_, Off) => {
  const press = vi.fn();
  const drawn = (disabled: boolean) => (
    <>
      <Off onClick={press} disabled={disabled} />
      <button>After</button>
    </>
  );
  const { rerender } = render(drawn(false));
  const button = (screen.queryByRole("switch") ?? screen.getByRole("button", { name: "Go" })) as HTMLButtonElement;
  await userEvent.click(button);
  expect(press).toHaveBeenCalledTimes(1);

  // A browser takes focus from a real `disabled`.
  rerender(drawn(true));
  expect(button.disabled).toBe(false);
  expect(button.getAttribute("aria-disabled")).toBe("true");
  expect(document.activeElement).toBe(button);
  await userEvent.keyboard("{Enter}");
  await userEvent.click(button);
  expect(press).toHaveBeenCalledTimes(1);

  // Left, it's passed over.
  await userEvent.tab();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "After" }));
  expect(button.disabled).toBe(true);
  expect(button.hasAttribute("aria-disabled")).toBe(false);
});

test("a choice that goes off as it's saved keeps the focus, and can't be chosen till it's back", async () => {
  const choose = vi.fn();
  const drawn = (value: string, disabled: boolean) => (
    <>
      <Choice
        legend="Who"
        options={["all", "some"].map((v) => ({ value: v, label: v }))}
        value={value}
        onChange={choose}
        disabled={disabled}
      />
      <button>After</button>
    </>
  );
  const { rerender } = render(drawn("all", false));
  const radio = (name: string) => screen.getByRole<HTMLInputElement>("radio", { name });
  await userEvent.click(radio("some"));
  expect(choose.mock.calls).toEqual([["some"]]);

  // A browser takes focus from a real `disabled`.
  rerender(drawn("all", true));
  expect(document.activeElement).toBe(radio("some"));
  expect(radio("some").disabled).toBe(false);
  expect(radio("some").getAttribute("aria-disabled")).toBe("true");
  expect(radio("all").disabled).toBe(true);
  await userEvent.click(radio("some"));
  expect(choose).toHaveBeenCalledTimes(1);

  rerender(drawn("some", false));
  expect(radio("some").checked).toBe(true);
  expect(radio("some").hasAttribute("aria-disabled")).toBe(false);
  expect(document.activeElement).toBe(radio("some"));

  // Left while off, it's passed over.
  rerender(drawn("some", true));
  await userEvent.tab();
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "After" }));
  expect(radio("some").disabled).toBe(true);
});

test("a field is labelled, and described by its hint and its error", () => {
  render(
    <Field label="Password" name="password" type="password" hint="At least 8 characters." error="It's too short." />,
  );
  const input = screen.getByLabelText("Password");
  expect(input.getAttribute("aria-invalid")).toBe("true");
  expect(input.hasAttribute("required")).toBe(true);
  const described = (input.getAttribute("aria-describedby") ?? "")
    .split(" ")
    .map((id) => document.getElementById(id)?.textContent);
  expect(described).toEqual(["At least 8 characters.", "It's too short."]);
});

test("a password can be shown and hidden again", async () => {
  render(<Field label="Password" name="password" type="password" />);
  const input = screen.getByLabelText("Password");
  expect(input.getAttribute("type")).toBe("password");
  await userEvent.click(screen.getByRole("button", { name: "Show password" }));
  expect(input.getAttribute("type")).toBe("text");
  await userEvent.click(screen.getByRole("button", { name: "Hide password" }));
  expect(input.getAttribute("type")).toBe("password");
});

test("a field can hold another control, labelled the same way", () => {
  render(
    <Field label="Kind" hint="What's in it.">
      {(control) => (
        <select {...control}>
          <option>Movies</option>
        </select>
      )}
    </Field>,
  );
  const select = screen.getByLabelText("Kind");
  expect(select.tagName).toBe("SELECT");
  expect(document.getElementById(select.getAttribute("aria-describedby") ?? "")?.textContent).toBe("What's in it.");
});

test("a switch turns on and off, named by its label", async () => {
  function Wrapped() {
    const [on, setOn] = useState(false);
    return <Switch label="Convert video" hint="Uses the server's processor." checked={on} onChange={setOn} />;
  }
  render(<Wrapped />);
  const toggle = screen.getByRole("switch", { name: "Convert video" });
  expect(toggle.getAttribute("aria-checked")).toBe("false");
  await userEvent.click(toggle);
  expect(toggle.getAttribute("aria-checked")).toBe("true");
  expect(document.getElementById(toggle.getAttribute("aria-describedby") ?? "")?.textContent).toBe(
    "Uses the server's processor.",
  );
});

test("a number steps within its limits, and what's typed is kept within them", async () => {
  const changed = vi.fn();
  function Wrapped() {
    const [n, setN] = useState(1);
    return (
      <NumberStepper
        label="Video conversions"
        value={n}
        min={0}
        max={3}
        onChange={(v) => {
          changed(v);
          setN(v);
        }}
      />
    );
  }
  render(<Wrapped />);
  const user = userEvent.setup();
  const field = screen.getByLabelText("Video conversions") as HTMLInputElement;
  await user.click(screen.getByRole("button", { name: "More: Video conversions" }));
  await user.click(screen.getByRole("button", { name: "More: Video conversions" }));
  expect(field.value).toBe("3");
  expect(screen.getByRole("button", { name: "More: Video conversions" }).getAttribute("aria-disabled")).toBe("true");
  await user.clear(field);
  await user.type(field, "-4");
  await user.tab();
  expect(field.value).toBe("0");
  expect(changed.mock.calls.map(([v]) => v)).toEqual([2, 3, 0]);
  expect((screen.getByRole("button", { name: "Fewer: Video conversions" }) as HTMLButtonElement).disabled).toBe(true);
});

test("a number typed between steps goes to the nearest step", async () => {
  const changed = vi.fn();
  render(<NumberStepper label="Minutes" value={0} min={0} max={60} step={5} onChange={changed} />);
  const field = screen.getByLabelText("Minutes");
  await userEvent.clear(field);
  await userEvent.type(field, "7");
  await userEvent.tab();
  expect(changed).toHaveBeenCalledWith(5);
});

test("a number typed in a dialog that edits is a change at once, and Enter sends nothing while Save is off", async () => {
  const sent = vi.fn();
  const closed = vi.fn();
  function Limit() {
    const [n, setN] = useState(2);
    return (
      <Dialog open title="Limit" onClose={closed} editor={{ dirty: n !== 2 }}>
        <form
          onSubmit={(event) => {
            event.preventDefault();
            sent(n);
          }}
        >
          <NumberStepper label="Connections" value={n} min={5} max={1000} onChange={setN} asTyped />
          <DialogSave>Save</DialogSave>
        </form>
      </Dialog>
    );
  }
  render(<Limit />);
  const field = screen.getByLabelText<HTMLInputElement>("Connections");
  const save = screen.getByRole("button", { name: "Save" });
  const pressed = vi.fn((event: Event) => event.defaultPrevented);
  save.addEventListener("click", pressed);
  field.focus();
  // Left as it was: held to the least allowed only once something's typed.
  await userEvent.clear(field);
  await userEvent.keyboard("{Enter}");
  await waitFor(() => expect(pressed).toHaveBeenCalledTimes(1));
  expect(sent).not.toHaveBeenCalled();
  // Emptied after a digit, it goes back to what it was, not to the digit.
  await userEvent.clear(field);
  await userEvent.type(field, "9{Backspace}");
  expect(save.getAttribute("aria-disabled")).toBe("true");
  await userEvent.tab();
  expect(field.value).toBe("2");
  // On the way to 15, "1" isn't put right under the person typing.
  await userEvent.clear(field);
  await userEvent.type(field, "15");
  expect(field.value).toBe("15");
  expect(save.getAttribute("aria-disabled")).toBe("false");
  fireEvent(field.closest("dialog")!, new Event("cancel", { cancelable: true }));
  expect(await screen.findByRole("dialog", { name: "Discard changes?" })).toBeTruthy();
  expect(closed).not.toHaveBeenCalled();
  await userEvent.click(screen.getByRole("button", { name: "Keep editing" }));
  await userEvent.type(field, "{Enter}");
  await waitFor(() => expect(sent).toHaveBeenCalledWith(15));
});

test("a notice is an alert only for a person's own error", () => {
  render(
    <>
      <Notice tone="trouble" title="The server is busy." />
      <Problem error={new Error("The sign-in name or password is wrong.")} retry={() => undefined} />
    </>,
  );
  expect(screen.getByRole("status").textContent).toBe("The server is busy.");
  const alert = screen.getByRole("alert");
  expect(alert.textContent).toMatch(/^The sign-in name or password is wrong\./);
  expect(screen.getByRole("button", { name: "Try again" })).toBeTruthy();
});

test("a badge, a skeleton, a spinner and an empty state draw what they're given", () => {
  render(
    <>
      <Badge tone="count">4</Badge>
      <Skeleton className="h-4" />
      <Spinner />
      <EmptyState level={1} icon="search" title="Nothing found." action={<Button>Clear</Button>}>
        Try another spelling.
      </EmptyState>
    </>,
  );
  expect(screen.getByText("4")).toBeTruthy();
  expect(document.querySelector("[data-skeleton]")?.getAttribute("aria-hidden")).toBe("true");
  expect(document.querySelector("[data-spinner]")?.getAttribute("aria-hidden")).toBe("true");
  expect(screen.getByRole("heading", { level: 1, name: "Nothing found." })).toBeTruthy();
  expect(screen.getByText("Try another spelling.")).toBeTruthy();
});

test("a dialog asks, and Escape or Cancel closes it", async () => {
  function Wrapped({ onRemove }: { onRemove: () => void }) {
    const [open, setOpen] = useState(true);
    return (
      <Dialog
        open={open}
        onClose={() => setOpen(false)}
        title="Remove Movies?"
        description="Nothing on disk is touched."
      >
        <DialogFoot cancel="Cancel">
          <Button kind="danger-fill" onClick={onRemove}>
            Remove the library
          </Button>
        </DialogFoot>
      </Dialog>
    );
  }
  const remove = vi.fn();
  render(<Wrapped onRemove={remove} />);
  const dialog = screen.getByRole("dialog", { name: "Remove Movies?" });
  expect(dialog.hasAttribute("open")).toBe(true);
  expect(document.getElementById(dialog.getAttribute("aria-describedby") ?? "")?.textContent).toBe(
    "Nothing on disk is touched.",
  );
  await userEvent.click(screen.getByRole("button", { name: "Remove the library" }));
  expect(remove).toHaveBeenCalled();
  dialog.dispatchEvent(new Event("cancel", { cancelable: true }));
  await vi.waitFor(() => expect(dialog.hasAttribute("open")).toBe(false));
});

test("a dialog the browser closes by itself tells the page", () => {
  const closed = vi.fn();
  render(<Dialog open onClose={closed} title="Remove Movies?" />);
  const dialog = screen.getByRole("dialog", { name: "Remove Movies?" });
  dialog.removeAttribute("open");
  dialog.dispatchEvent(new Event("close"));
  expect(closed).toHaveBeenCalledTimes(1);
});

function MenuWith({ inner }: { inner?: boolean }) {
  const [open, setOpen] = useState(false);
  const [innerOpen, setInnerOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  const innerTrigger = useRef<HTMLButtonElement>(null);
  return (
    <>
      <button ref={trigger} type="button" onClick={() => setOpen(!open)}>
        Open
      </button>
      <p>Outside</p>
      <Menu label="Choices" open={open} onClose={() => setOpen(false)} trigger={trigger}>
        <button type="button">First</button>
        <button type="button" role="radio" aria-checked="true">
          Chosen
        </button>
        {inner && (
          <>
            <button ref={innerTrigger} type="button" onClick={() => setInnerOpen(true)}>
              More
            </button>
            <Menu label="Inner" open={innerOpen} onClose={() => setInnerOpen(false)} trigger={innerTrigger}>
              <button type="button">Deeper</button>
            </Menu>
          </>
        )}
      </Menu>
    </>
  );
}

test("a menu starts on the chosen choice, and Escape closes it back to its trigger", async () => {
  const user = userEvent.setup();
  render(<MenuWith />);
  await user.click(screen.getByRole("button", { name: "Open" }));
  expect(document.activeElement?.textContent).toBe("Chosen");
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Choices" })).toBeNull();
  expect(document.activeElement?.textContent).toBe("Open");
});

test("a menu closing leaves focus where the page has put it itself", async () => {
  const user = userEvent.setup();
  function Page() {
    const [open, setOpen] = useState(false);
    const next = useRef<HTMLButtonElement>(null);
    const close = () => {
      setOpen(false);
      next.current?.focus();
    };
    return (
      <>
        <MenuButton
          open={open}
          onOpenChange={(to) => (to ? setOpen(true) : close())}
          button="Open"
          label="Choices"
          title="Choices"
        >
          <button type="button">Chosen</button>
        </MenuButton>
        <button ref={next} type="button">
          Next
        </button>
      </>
    );
  }
  render(<Page />);
  for (const leave of [
    () => user.keyboard("{Escape}"),
    () => user.click(screen.getByRole("button", { name: "Done" })),
  ]) {
    await user.click(screen.getByRole("button", { name: "Open" }));
    await leave();
    expect(document.activeElement?.textContent).toBe("Next");
  }
});

test("a press outside a menu closes it, and does nothing else", async () => {
  const user = userEvent.setup();
  const pressed = vi.fn();
  render(
    <>
      <MenuWith />
      <button type="button" onClick={pressed}>
        Elsewhere
      </button>
    </>,
  );
  await user.click(screen.getByRole("button", { name: "Open" }));
  await user.click(screen.getByRole("button", { name: "Elsewhere" }));
  expect(screen.queryByRole("dialog", { name: "Choices" })).toBeNull();
  expect(pressed).not.toHaveBeenCalled();
  // Closed, the next press does what it says.
  await user.click(screen.getByRole("button", { name: "Elsewhere" }));
  expect(pressed).toHaveBeenCalledTimes(1);
});

test("a menu of places starts on the one you're in", async () => {
  function Places() {
    const [open, setOpen] = useState(false);
    const trigger = useRef<HTMLButtonElement>(null);
    return (
      <>
        <button ref={trigger} type="button" onClick={() => setOpen(true)}>
          Libraries
        </button>
        <Menu label="Libraries" open={open} onClose={() => setOpen(false)} trigger={trigger}>
          <a href="/libraries/l1">Movies</a>
          <a href="/libraries/l2" aria-current="page">
            Films
          </a>
        </Menu>
      </>
    );
  }
  render(<Places />);
  await userEvent.click(screen.getByRole("button", { name: "Libraries" }));
  expect(document.activeElement?.textContent).toBe("Films");
});

test("Escape closes only the innermost menu", async () => {
  const user = userEvent.setup();
  render(<MenuWith inner />);
  await user.click(screen.getByRole("button", { name: "Open" }));
  await user.click(screen.getByRole("button", { name: "More" }));
  expect(document.activeElement?.textContent).toBe("Deeper");
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Inner" })).toBeNull();
  expect(screen.getByRole("dialog", { name: "Choices" })).toBeTruthy();
  expect(document.activeElement?.textContent).toBe("More");
  await user.keyboard("{Escape}");
  expect(screen.queryByRole("dialog", { name: "Choices" })).toBeNull();
});

test("the server bar offers what helps for each state", async () => {
  const retry = vi.fn();
  const reload = vi.fn();
  const later = vi.fn();
  const { rerender } = render(<ServerBar state="offline" onRetry={retry} />);
  expect(screen.getByText(/Can't reach the server\./)).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Try now" }));
  expect(retry).toHaveBeenCalled();

  rerender(<ServerBar state="offline" onRetry={retry} retrying />);
  expect(screen.getByRole("button", { name: "Trying…" }).getAttribute("aria-busy")).toBe("true");

  rerender(<ServerBar state="back" />);
  expect(screen.getByText("Connected again.")).toBeTruthy();

  rerender(<ServerBar state="newer" onReload={reload} onLater={later} />);
  await userEvent.click(screen.getByRole("button", { name: "Reload" }));
  await userEvent.click(screen.getByRole("button", { name: "Later" }));
  expect(reload).toHaveBeenCalled();
  expect(later).toHaveBeenCalled();
});

test("a touch outside a menu that turns into a scroll lets the next tap through", async () => {
  const pressed = vi.fn();
  render(
    <>
      <MenuWith />
      <button type="button" onClick={pressed}>
        Elsewhere
      </button>
    </>,
  );
  await userEvent.click(screen.getByRole("button", { name: "Open" }));
  const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
  fireEvent.pointerDown(elsewhere);
  fireEvent.pointerCancel(elsewhere);
  expect(screen.queryByRole("dialog", { name: "Choices" })).toBeNull();
  fireEvent.click(elsewhere);
  expect(pressed).toHaveBeenCalledTimes(1);
});

test("a menu whose current place can't take focus starts on its first link", async () => {
  function Places() {
    const [open, setOpen] = useState(false);
    const trigger = useRef<HTMLButtonElement>(null);
    return (
      <>
        <button ref={trigger} type="button" onClick={() => setOpen(true)}>
          Places
        </button>
        <Menu label="Places" open={open} onClose={() => setOpen(false)} trigger={trigger}>
          <span aria-current="page">Here</span>
          <a href="/there">There</a>
        </Menu>
      </>
    );
  }
  render(<Places />);
  await userEvent.click(screen.getByRole("button", { name: "Places" }));
  expect(document.activeElement?.textContent).toBe("There");
});

test("a dialog taken off the page while open closes first, so its opener gets focus back", () => {
  const { container, unmount } = render(<Dialog open onClose={() => {}} title="Remove Movies?" />);
  const dialog = container.querySelector("dialog")!;
  expect(dialog.open).toBe(true);
  unmount();
  expect(dialog.open).toBe(false);
});

test("a dialog closed and opened again by the page stays open", () => {
  const closed = vi.fn();
  const { rerender } = render(<Dialog open onClose={closed} title="Edit" />);
  rerender(<Dialog open={false} onClose={closed} title="Edit" />);
  rerender(<Dialog open onClose={closed} title="Edit" />);
  const dialog = screen.getByRole("dialog", { name: "Edit" });
  // The close event of the page's own close, heard late.
  dialog.dispatchEvent(new Event("close"));
  expect(closed).not.toHaveBeenCalled();
  expect(dialog.hasAttribute("open")).toBe(true);
});

test("a stepper with a fractional step keeps to its steps exactly", async () => {
  const changed = vi.fn();
  render(<NumberStepper label="Speed" value={1} min={0} max={2} step={0.1} onChange={changed} />);
  const field = screen.getByLabelText("Speed");
  await userEvent.clear(field);
  await userEvent.type(field, "0.3");
  await userEvent.tab();
  expect(changed).toHaveBeenCalledWith(0.3);
});

test("a press outside that ends without a click lets the next click through", async () => {
  const pressed = vi.fn();
  render(
    <>
      <MenuWith />
      <button type="button" onClick={pressed}>
        Elsewhere
      </button>
    </>,
  );
  await userEvent.click(screen.getByRole("button", { name: "Open" }));
  const elsewhere = screen.getByRole("button", { name: "Elsewhere" });
  vi.useFakeTimers();
  onTestFinished(() => void vi.useRealTimers());
  fireEvent.pointerDown(elsewhere);
  fireEvent.pointerUp(document.body, { pointerType: "mouse" });
  // Well before the second after which any press is over, and nothing's left to wait for it.
  vi.advanceTimersByTime(10);
  expect(vi.getTimerCount()).toBe(0);
  fireEvent.click(elsewhere);
  expect(pressed).toHaveBeenCalledTimes(1);

  // One that ends with its click has nothing left to wait for either.
  fireEvent.click(screen.getByRole("button", { name: "Open" }));
  fireEvent.pointerDown(elsewhere);
  fireEvent.pointerUp(elsewhere, { pointerType: "touch" });
  fireEvent.click(elsewhere);
  expect(pressed).toHaveBeenCalledTimes(1);
  vi.advanceTimersByTime(10);
  expect(vi.getTimerCount()).toBe(0);
});

test("a stepper's buttons keep to its steps, and a step off from a fractional start", async () => {
  const changed = vi.fn();
  function Wrapped() {
    const [n, setN] = useState(0.2);
    return (
      <NumberStepper label="Gain" value={n} min={0.05} max={2} step={0.1} onChange={(v) => (changed(v), setN(v))} />
    );
  }
  render(<Wrapped />);
  const field = screen.getByLabelText("Gain");
  expect(field.getAttribute("inputmode")).toBe("decimal");
  await userEvent.click(screen.getByRole("button", { name: "More: Gain" }));
  expect(changed).toHaveBeenLastCalledWith(0.35);
  await userEvent.clear(field);
  await userEvent.type(field, "0.15");
  await userEvent.tab();
  expect(changed).toHaveBeenLastCalledWith(0.15);
});

test("a part that fails to load says so, with Reload, rather than blanking the page", () => {
  const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
  function Gone(): never {
    throw new TypeError("Failed to fetch dynamically imported module");
  }
  render(
    <>
      <p>The shell</p>
      <LoadBoundary what="Settings">
        <Gone />
      </LoadBoundary>
    </>,
  );
  quiet.mockRestore();
  expect(screen.getByText("The shell")).toBeTruthy();
  expect(screen.getByRole("alert").textContent).toContain("Settings couldn't load.");
  expect(screen.getByRole("button", { name: "Reload" })).toBeTruthy();
});

test("a part with a fault says so, apart from one that didn't load", () => {
  const logged = vi.spyOn(console, "error").mockImplementation(() => {});
  function Broken(): never {
    throw new TypeError("Cannot read properties of undefined");
  }
  render(
    <LoadBoundary what="Settings">
      <Broken />
    </LoadBoundary>,
  );
  expect(screen.getByRole("alert").textContent).toContain("Something went wrong showing Settings.");
  logged.mockRestore();
});

test("a stepper shows its value again when what was set didn't hold, keeping focus", async () => {
  function Failing() {
    const [revision, setRevision] = useState(0);
    return (
      <NumberStepper
        label="Streams"
        value={4}
        min={1}
        max={8}
        revision={revision}
        onChange={() => setRevision((n) => n + 1)}
      />
    );
  }
  render(<Failing />);
  const more = screen.getByRole("button", { name: "More: Streams" });
  await userEvent.click(more);
  expect((screen.getByLabelText("Streams") as HTMLInputElement).value).toBe("4");
  expect(document.activeElement).toBe(more);
});

test("a part whose styles didn't come didn't load either", () => {
  const quiet = vi.spyOn(console, "error").mockImplementation(() => {});
  function NoStyles(): never {
    throw new Error("preload failed: /assets/SettingsPage-abc.css");
  }
  render(
    <LoadBoundary what="Settings">
      <NoStyles />
    </LoadBoundary>,
  );
  quiet.mockRestore();
  expect(screen.getByRole("alert").textContent).toContain("Settings couldn't load.");
});

test("a field marked wrong by a notice elsewhere is described by it", () => {
  render(
    <>
      <p id="notice">They don't match.</p>
      <Field label="Password" name="password" invalid describedBy="notice" />
    </>,
  );
  const input = screen.getByLabelText("Password");
  expect(input.getAttribute("aria-invalid")).toBe("true");
  expect(document.getElementById(input.getAttribute("aria-describedby") ?? "")?.textContent).toBe("They don't match.");
});

test("Enter in a number field submits what's typed, not what was there", async () => {
  const submitted = vi.fn();
  function Form() {
    const [n, setN] = useState(4);
    return (
      <form
        onSubmit={(e) => {
          e.preventDefault();
          submitted(n);
        }}
      >
        <NumberStepper label="Streams" value={n} min={1} max={20} onChange={setN} />
      </form>
    );
  }
  render(<Form />);
  const field = screen.getByLabelText("Streams");
  await userEvent.clear(field);
  await userEvent.type(field, "12{Enter}");
  await waitFor(() => expect(submitted).toHaveBeenCalledWith(12));
  expect(submitted).toHaveBeenCalledTimes(1);
});

function Editing(props: { saving?: boolean; onClosed: () => void }) {
  const [open, setOpen] = useState(true);
  const [name, setName] = useState("");
  // A value filled in once it loads isn't a change.
  useEffect(() => setName("BBC One"), []);
  return (
    <Dialog
      open={open}
      onClose={() => {
        setOpen(false);
        props.onClosed();
      }}
      title="BBC One"
      editor={{ saving: props.saving }}
    >
      <form className="flex flex-col gap-4">
        <Field label="Name" value={name} onChange={(event) => setName(event.target.value)} />
        <Field label="Number" defaultValue="101" />
        <DialogFoot cancel="Cancel">
          <Button kind="primary">Save</Button>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

const asked = { title: "Delete Late Night?", confirm: "Delete it", onConfirm: () => {}, onCancel: () => {} };
/** A dialog's buttons as they're met, each with its look. */
const looks = (dialog: HTMLElement) =>
  within(dialog)
    .getAllByRole("button")
    .map((button) => [
      button.textContent,
      button.matches(".bg-danger") ? "filled danger" : button.matches(".bg-primary") ? "primary" : "",
      button.matches(".border") ? "outlined" : "",
    ]);

test("Remove is at a foot's other end, and on a phone comes last, as it's drawn", () => {
  const foot = () => {
    const { unmount } = render(
      <DialogFoot cancel="Cancel" remove={{ label: "Remove", onClick: () => {} }}>
        <DialogSave>Save</DialogSave>
      </DialogFoot>,
    );
    const names = screen.getAllByRole("button").map((button) => button.textContent);
    unmount();
    return names;
  };
  expect(foot()).toEqual(["Remove", "Cancel", "Save"]);
  vi.stubGlobal("matchMedia", (query: string) => ({
    matches: query === "(max-width: 480px)",
    addEventListener: () => {},
    removeEventListener: () => {},
  }));
  try {
    expect(foot()).toEqual(["Cancel", "Save", "Remove"]);
  } finally {
    vi.unstubAllGlobals();
  }
});

test("a question has Cancel first, focused and plain, then its action, filled", async () => {
  const { rerender } = render(<AskFirst {...asked}>It goes for good.</AskFirst>);
  const dialog = screen.getByRole("dialog", { name: "Delete Late Night?" });
  const cancel = ["Cancel", "", ""];
  expect(looks(dialog)).toEqual([cancel, ["Delete it", "filled danger", ""]]);
  expect(document.activeElement?.textContent).toBe("Cancel");
  rerender(
    <AskFirst {...asked} kind="primary">
      It can be undone.
    </AskFirst>,
  );
  expect(looks(dialog)).toEqual([cancel, ["Delete it", "primary", ""]]);
  rerender(
    <AskFirst {...asked} preferred={{ label: "Change it", run: () => {} }}>
      It won’t help.
    </AskFirst>,
  );
  expect(looks(dialog)).toEqual([cancel, ["Delete it", "", "outlined"], ["Change it", "primary", ""]]);
  // On its way, Cancel waits; nothing left to ask, there's only the way out.
  rerender(
    <AskFirst {...asked} busy="Deleting…">
      It goes for good.
    </AskFirst>,
  );
  expect(within(dialog).getByRole("button", { name: "Cancel" }).getAttribute("aria-disabled")).toBe("true");
  rerender(
    <AskFirst {...asked} over>
      It has gone.
    </AskFirst>,
  );
  expect(looks(dialog)).toEqual([["Close", "", ""]]);
});

test("an editing dialog closes at once unchanged, and asks before discarding its changes", async () => {
  const user = userEvent.setup();
  const closed = vi.fn();
  const { unmount } = render(<Editing onClosed={closed} />);
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  expect(closed).toHaveBeenCalledTimes(1);
  expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull();
  unmount();

  closed.mockClear();
  render(<Editing onClosed={closed} />);
  const number = screen.getByLabelText("Number");
  await user.type(number, "2");
  await user.click(screen.getByRole("button", { name: "Cancel" }));
  const ask = await screen.findByRole("dialog", { name: "Discard changes?" });
  expect(within(ask).getByText("Your changes aren't saved.")).toBeTruthy();
  expect(document.activeElement).toBe(within(ask).getByRole("button", { name: "Keep editing" }));
  expect(looks(ask)).toEqual([
    ["Keep editing", "", ""],
    ["Discard changes", "filled danger", ""],
  ]);
  expect(closed).not.toHaveBeenCalled();
  await user.click(within(ask).getByRole("button", { name: "Discard changes" }));
  expect(closed).toHaveBeenCalledTimes(1);
});

test("an editor over an editor: each question has a name and words of its own", async () => {
  const user = userEvent.setup();
  render(
    <>
      <Editing onClosed={() => {}} />
      <Editing onClosed={() => {}} />
    </>,
  );
  for (const editor of screen.getAllByRole("dialog", { name: "BBC One" })) {
    await user.type(within(editor).getByLabelText("Number"), "2");
    await user.click(within(editor).getByRole("button", { name: "Cancel" }));
  }
  const asked = screen.getAllByRole("dialog", { name: "Discard changes?" });
  expect(asked).toHaveLength(2);
  for (const ask of asked)
    for (const by of ["aria-labelledby", "aria-describedby"])
      expect(ask.contains(document.getElementById(ask.getAttribute(by)!))).toBe(true);
});

test("on a TV, the remote's Back on a changed dialog asks, and Back on the question keeps editing", async () => {
  const user = userEvent.setup();
  const closed = vi.fn();
  turnOnTv();
  try {
    render(<Editing onClosed={closed} />);
    const number = screen.getByLabelText("Number");
    editFocused(number, "1012");
    act(() => void padPress("GoBack"));
    const ask = await screen.findByRole("dialog", { name: "Discard changes?" });
    act(() => void padPress("GoBack"));
    await vi.waitFor(() => expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull());
    expect(ask.hasAttribute("open")).toBe(false);
    expect(closed).not.toHaveBeenCalled();
    await vi.waitFor(() => expect(document.activeElement).toBe(number));
    // Put back by hand, Back closes it at once.
    await user.clear(number);
    await user.type(number, "101");
    await vi.waitFor(() => {
      act(() => void padPress("GoBack"));
      expect(closed).toHaveBeenCalledTimes(1);
    });
    expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull();
  } finally {
    stopTv();
  }
});

test("a dialog saving can't be closed: Escape, Back and Cancel wait", async () => {
  const closed = vi.fn();
  render(<Editing saving onClosed={closed} />);
  const dialog = screen.getByRole("dialog", { name: "BBC One" });
  expect(screen.getByRole("button", { name: "Cancel" }).hasAttribute("disabled")).toBe(true);
  const escape = new KeyboardEvent("keydown", { key: "Escape", bubbles: true, cancelable: true });
  screen.getByLabelText("Number").dispatchEvent(escape);
  expect(escape.defaultPrevented).toBe(true);
  dialog.dispatchEvent(new Event("cancel", { cancelable: true }));
  expect(closed).not.toHaveBeenCalled();
  expect(screen.queryByRole("dialog", { name: "Discard changes?" })).toBeNull();
});

test("a nested modal closes while attached and leaves the outer dialog open", () => {
  function Modal({ child = false }: { child?: boolean }) {
    const modal = useModal();
    return <dialog {...modal}>{child && <Modal />}</dialog>;
  }
  const view = render(<Modal child />);
  const [outer, inner] = document.querySelectorAll("dialog");
  const connected: boolean[] = [];
  inner!.close = () => connected.push(inner!.isConnected);
  view.rerender(<Modal />);
  expect(connected).toEqual([true]);
  expect(outer!.open).toBe(true);
});

test("a section a problem opened stays open once the problem clears", () => {
  function Section({ problem }: { problem: boolean }) {
    return (
      <details {...useOpened(problem)}>
        <summary>Limits</summary>
      </details>
    );
  }
  const { rerender } = render(<Section problem={false} />);
  const details = screen.getByText("Limits").closest("details")!;
  expect(details.open).toBe(false);
  rerender(<Section problem />);
  expect(details.open).toBe(true);
  rerender(<Section problem={false} />);
  expect(details.open).toBe(true);
});

/** A name to save; "x" is refused by the form, and "y" by the server. */
function Naming({ save }: { save: (name: string) => Promise<string | undefined> }) {
  const [error, setError] = useState<string>();
  const [saving, setSaving] = useState(false);
  return (
    <Dialog open onClose={() => undefined} title="Rename it" editor={{ saving }}>
      <form
        noValidate
        onSubmit={(event) => {
          event.preventDefault();
          const name = String(new FormData(event.currentTarget).get("name"));
          setError(name === "x" ? "Longer." : undefined);
          if (name === "x") return;
          setSaving(true);
          void save(name).then((refused) => {
            setSaving(false);
            setError(refused);
          });
        }}
      >
        <Field label="Name" name="name" defaultValue="Den" error={error} />
        <DialogFoot cancel="Cancel">
          <DialogSave busy={saving && "Saving…"}>Save</DialogSave>
        </DialogFoot>
      </form>
    </Dialog>
  );
}

/** One that works or is off, in a form it sends. */
function Asking(props: { busy?: boolean; disabled?: boolean; onSend: () => void; onClick?: () => void }) {
  return (
    <form
      onSubmit={(event) => {
        event.preventDefault();
        props.onSend();
      }}
    >
      <Field label="Name" name="name" />
      <div onClick={props.onClick}>
        <Button type="submit" busy={props.busy && "Sending…"} disabled={props.disabled} onClick={props.onClick}>
          Send
        </Button>
      </div>
    </form>
  );
}

test("a button keeps focus while it's busy, says so, and does nothing more", async () => {
  const user = userEvent.setup();
  const send = vi.fn();
  const clicked = vi.fn();
  const { rerender } = render(<Asking onSend={send} onClick={clicked} />);
  const button = screen.getByRole("button", { name: "Send" }) as HTMLButtonElement;
  button.focus();
  rerender(<Asking busy onSend={send} onClick={clicked} />);
  expect(button.textContent).toBe("Sending…");
  // A browser takes focus from one that's `disabled`; the tests' own doesn't.
  expect(button.disabled).toBe(false);
  expect(button.getAttribute("aria-disabled")).toBe("true");
  expect(button.getAttribute("aria-busy")).toBe("true");
  await user.keyboard("{Enter}");
  await user.click(button);
  await user.type(screen.getByLabelText("Name"), "x{Enter}");
  expect(send).not.toHaveBeenCalled();
  expect(clicked).not.toHaveBeenCalled();
  rerender(<Asking onSend={send} />);
  expect(button.hasAttribute("aria-disabled")).toBe(false);
  await user.click(button);
  expect(send).toHaveBeenCalledTimes(1);
});

test("a button turned off while it has focus keeps it until it's left", async () => {
  const user = userEvent.setup();
  const send = vi.fn();
  const { rerender } = render(<Asking onSend={send} />);
  const button = screen.getByRole("button", { name: "Send" }) as HTMLButtonElement;
  button.focus();
  rerender(<Asking disabled onSend={send} />);
  expect(button.disabled).toBe(false);
  expect(button.getAttribute("aria-disabled")).toBe("true");
  await user.keyboard("{Enter}");
  expect(send).not.toHaveBeenCalled();
  // Another window: it still has the page's focus.
  fireEvent.blur(button);
  expect(button.disabled).toBe(false);
  await user.click(screen.getByLabelText("Name"));
  expect(button.disabled).toBe(true);
  expect(button.hasAttribute("aria-disabled")).toBe(false);
});

test("Save waits, still focusable, until something changes, and again once it's put back", async () => {
  const save = vi.fn(() => Promise.resolve(undefined));
  render(<Naming save={save} />);
  const button = screen.getByRole("button", { name: "Save" });
  const name = screen.getByLabelText("Name");
  expect(button.getAttribute("aria-disabled")).toBe("true");
  expect(button.hasAttribute("disabled")).toBe(false);
  await userEvent.click(button);
  await userEvent.type(name, "{Enter}");
  expect(save).not.toHaveBeenCalled();
  await userEvent.type(name, "s");
  expect(button.getAttribute("aria-disabled")).toBe("false");
  await userEvent.type(name, "{Backspace}");
  expect(button.getAttribute("aria-disabled")).toBe("true");
  await userEvent.type(name, "s{Enter}");
  expect(save).toHaveBeenCalledExactlyOnceWith("Dens");
});

test("while it saves, Save keeps focus and sends nothing more; refused, focus goes to the field in error", async () => {
  let answer: (refused?: string) => void = () => undefined;
  const save = vi.fn(() => new Promise<string | undefined>((done) => (answer = done)));
  render(<Naming save={save} />);
  const name = screen.getByLabelText("Name");
  await userEvent.clear(name);
  await userEvent.type(name, "x");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  // The form's own check.
  await waitFor(() => expect(document.activeElement).toBe(name));
  expect(save).not.toHaveBeenCalled();
  await userEvent.type(name, "y");
  await userEvent.click(screen.getByRole("button", { name: "Save" }));
  const busy = await screen.findByRole("button", { name: "Saving…" });
  expect(document.activeElement).toBe(busy);
  await userEvent.click(busy);
  expect(save).toHaveBeenCalledTimes(1);
  // The server's.
  await act(async () => answer("Taken."));
  expect(document.activeElement).toBe(name);
});

test("Escape on a dialog drawn in another closes only that one", async () => {
  const outer = vi.fn();
  const inner = vi.fn();
  function Inner() {
    const modal = useModal({ onClose: inner });
    return <dialog {...modal} aria-label="Over it" />;
  }
  render(
    <Dialog open onClose={outer} title="Edit it">
      <Inner />
    </Dialog>,
  );
  act(
    () => void screen.getByRole("dialog", { name: "Over it" }).dispatchEvent(new Event("cancel", { cancelable: true })),
  );
  expect(inner).toHaveBeenCalledTimes(1);
  expect(outer).not.toHaveBeenCalled();
});

test("a dialog opened again by nothing on the page gives focus to nothing, not to what opened it before", async () => {
  const page = (open: boolean) => (
    <>
      <button type="button">Open</button>
      <Dialog open={open} title="It" onClose={() => undefined} />
    </>
  );
  const view = render(page(false));
  const opener = screen.getByRole("button", { name: "Open" });
  opener.focus();
  view.rerender(page(true));
  opener.blur();
  view.rerender(page(false));
  await waitFor(() => expect(document.activeElement).toBe(opener));
  opener.blur();
  view.rerender(page(true));
  view.rerender(page(false));
  await act(async () => undefined);
  expect(document.activeElement).toBe(document.body);
});

test("any modal gives focus back to what opened it, though a question over it closes with it", async () => {
  function Modal({ child = false }: { child?: boolean }) {
    const modal = useModal({ opened: (element) => element.querySelector("button")?.focus() });
    return (
      <dialog {...modal}>
        <button type="button">In it</button>
        {child && <Modal />}
      </dialog>
    );
  }
  const view = render(<button type="button">Open</button>);
  const opener = screen.getByRole("button", { name: "Open" });
  opener.focus();
  const page = (open: boolean) => (
    <>
      <button type="button">Open</button>
      {open && <Modal child />}
      <input aria-label="Elsewhere" />
    </>
  );
  view.rerender(page(false));
  screen.getByRole("button", { name: "Open" }).focus();
  view.rerender(page(true));
  expect(document.activeElement?.textContent).toBe("In it");
  view.rerender(page(false));
  await waitFor(() => expect(document.activeElement).toBe(screen.getByRole("button", { name: "Open" })));
  // Focus the page puts somewhere itself as it closes stays there.
  view.rerender(page(true));
  view.rerender(page(false));
  screen.getByLabelText("Elsewhere").focus();
  await act(async () => undefined);
  expect(document.activeElement).toBe(screen.getByLabelText("Elsewhere"));
});
