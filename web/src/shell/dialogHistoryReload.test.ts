// Loaded again with a dialog open (in a file of its own: it's read once, as the page loads).
import { expect, test, vi } from "vitest";
import { routerWindow } from "./dialogHistory";

test("a page loaded again on a dialog's entry steps off it, and shows the router its own", async () => {
  history.replaceState({ key: "before", idx: 0 }, "", "/before");
  history.pushState({ key: "page", idx: 1 }, "", "/page");
  history.pushState({ key: "page", idx: 1, dialog: true }, "", "/page");
  const window = routerWindow();
  expect(window.history.state).toEqual({ key: "page", idx: 1 });
  expect(window.location.pathname).toBe("/page");
  // With no "pageshow" to wait for: the app may start after it.
  await vi.waitFor(() => expect(history.state).toEqual({ key: "page", idx: 1 }));
  const heard = vi.fn();
  window.addEventListener("popstate", heard);
  history.back();
  await vi.waitFor(() => expect(location.pathname).toBe("/before"));
  expect(heard).toHaveBeenCalledTimes(1);
  expect(window.history.state).toEqual({ key: "before", idx: 0 });
});
