import { expect, test, vi } from "vitest";
import { sayOver } from "./unpressed";

test("what a small player waits to show is said in the dialog open over it, or else on the page", async () => {
  const dialog = document.createElement("dialog");
  dialog.setAttribute("open", "");
  document.body.append(dialog);
  const region = () => document.getElementById("announce");
  sayOver("Seven isn't playing.");
  await vi.waitFor(() => expect(region()?.textContent).toBe("Seven isn't playing."));
  expect(region()?.parentElement).toBe(dialog);
  dialog.remove();
  sayOver("Nine isn't playing.");
  await vi.waitFor(() => expect(region()?.textContent).toBe("Nine isn't playing."));
  expect(region()?.parentElement).toBe(document.body);
});
