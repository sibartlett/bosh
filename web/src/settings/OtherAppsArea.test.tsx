import { cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { forgetShellShown } from "../shell/Shell";
import { me, serve, start } from "../testing";

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("Quick Connect turns off from its switch, and says what off means", async () => {
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/other-apps/settings": () => ({ status: 200, body: { quick_connect: true } }),
    "PATCH /api/v1/other-apps/settings": (body) => ({ status: 200, body }),
  });
  start("/settings/other-apps");
  const toggle = await screen.findByRole("switch", { name: /Quick Connect/ });
  expect(toggle.getAttribute("aria-checked")).toBe("true");
  await userEvent.click(toggle);
  await waitFor(() => expect(sent.filter((s) => s.route === "PATCH /api/v1/other-apps/settings").map((s) => s.body)).toEqual([{ quick_connect: false }]));
  expect(await screen.findByText(/Quick Connect off\. Saved\./)).toBeTruthy();
  expect(screen.getByText(/apps hide their Quick Connect button/)).toBeTruthy();
});
