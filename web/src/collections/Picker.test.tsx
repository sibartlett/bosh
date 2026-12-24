// The pickers' ticks (Picker.tsx): two changes to one list that settle out
// of turn, and a picker that goes on to another title.
import { act, renderHook } from "@testing-library/react";
import { expect, test } from "vitest";
import { useTicks } from "./Picker";

const list = { id: "p1" };

/** A picker whose answers from the server are never read again, each `change` and `settle` waiting to be let go. */
function picker(work: string) {
  const settles: (() => void)[] = [];
  const changes: (() => void)[] = [];
  const hook = renderHook(
    (props: { work: string }) =>
      useTicks({
        work: props.work,
        held: () => false,
        readAt: { w1: 1, w2: 2 }[props.work] ?? 0,
        change: (_, to) => new Promise<string>((resolve) => changes.push(() => resolve(to ? "Added." : "Removed."))),
        settle: () => new Promise<void>((resolve) => settles.push(resolve)),
      }),
    { initialProps: { work } },
  );
  return {
    hook,
    ticked: () => hook.result.current.isIn(list),
    /** Presses the list's box; its change is `changed(n)`'s to let go, its reading `read(n)`'s. */
    press: () => act(async () => void hook.result.current.toggle(list)),
    changed: (n: number) => act(async () => changes[n]!()),
    read: (n: number) => act(async () => settles[n]!()),
  };
}

test("the last change to a list is the one shown, whichever settles last", async () => {
  const { ticked, press, changed, read } = picker("w1");
  await press();
  await changed(0);
  expect(ticked()).toBe(true);
  await press();
  await changed(1);
  expect(ticked()).toBe(false);
  await read(1);
  await read(0);
  expect(ticked()).toBe(false);
});

test("a tick is its own title's, though the picker goes on to the next while it's made", async () => {
  const { hook, ticked, press, changed, read } = picker("w1");
  await press();
  hook.rerender({ work: "w2" });
  expect(ticked()).toBe(false);
  await changed(0);
  await read(0);
  expect(ticked()).toBe(false);
  hook.rerender({ work: "w1" });
  expect(ticked()).toBe(true);
});
