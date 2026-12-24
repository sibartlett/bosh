// The pickers' ticks (Picker.tsx): two changes to one list that settle out
// of turn, and a picker that goes on to another title.
import { act, renderHook } from "@testing-library/react";
import { expect, test } from "vitest";
import { useTicks } from "./Picker";

const list = { id: "p1" };

/** A picker whose answer from the server is never read again, each `settle` waiting to be let go. */
function picker(work: string) {
  const settles: (() => void)[] = [];
  const hook = renderHook(
    (props: { work: string }) =>
      useTicks({
        work: props.work,
        held: () => false,
        readAt: 0,
        change: async (_, to) => (to ? "Added." : "Removed."),
        settle: () => new Promise<void>((resolve) => settles.push(resolve)),
      }),
    { initialProps: { work } },
  );
  return { hook, settles, ticked: () => hook.result.current.isIn(list), press: () => hook.result.current.toggle(list) };
}

test("the last change to a list is the one shown, whichever settles last", async () => {
  const { settles, ticked, press } = picker("w1");
  await act(async () => void press());
  expect(ticked()).toBe(true);
  await act(async () => void press());
  expect(ticked()).toBe(false);
  expect(settles).toHaveLength(2);
  await act(async () => settles[1]!());
  await act(async () => settles[0]!());
  expect(ticked()).toBe(false);
});

test("a tick for one title isn't shown for the next", async () => {
  const { hook, settles, ticked, press } = picker("w1");
  await act(async () => void press());
  await act(async () => settles[0]!());
  expect(ticked()).toBe(true);
  hook.rerender({ work: "w2" });
  expect(ticked()).toBe(false);
});
