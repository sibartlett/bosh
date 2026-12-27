import { act, cleanup, render, screen } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { LoadBoundary } from "../ui";
import { playerOnDemand } from "./layer";

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
});

test("the player opens with the latest choice when its import resolves and stays loaded", async () => {
  const show = ({ title }: { title: string; mini: boolean }) => <p>{title}</p>;
  const page = { default: show };
  let finish!: (value: typeof page) => void;
  const load = vi.fn(() => new Promise<typeof page>((resolve) => (finish = resolve)));
  const Player = playerOnDemand(load);
  expect(load).not.toHaveBeenCalled();
  const view = render(<Player title="First" mini={false} />);
  expect(screen.getByText("Starting…")).toBeTruthy();
  view.rerender(<Player title="Next" mini />);
  expect(view.container.textContent).toBe("");
  await act(async () => finish(page));
  expect(view.container.textContent).toBe("Next");
  view.unmount();
  render(<Player title="Again" mini={false} />);
  expect(screen.getByText("Again")).toBeTruthy();
  expect(load).toHaveBeenCalledOnce();
});

test("a player closed before the import arrives never mounts", async () => {
  const show = vi.fn(() => null);
  const Player = playerOnDemand(async () => ({ default: show }));
  render(<Player mini={false} />).unmount();
  await act(async () => {});
  expect(show).not.toHaveBeenCalled();
});

test("an import failure reaches the player's load boundary", async () => {
  vi.spyOn(console, "error").mockImplementation(() => {});
  const Player = playerOnDemand(async () => {
    throw new TypeError("Failed to fetch dynamically imported module");
  });
  render(
    <LoadBoundary what="The player">
      <Player mini={false} />
    </LoadBoundary>,
  );
  expect(await screen.findByRole("button", { name: "Reload" })).toBeTruthy();
});
