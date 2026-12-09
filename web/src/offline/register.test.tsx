import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it, vi } from "vitest";
import { reachable, OfflinePage } from "./OfflinePage";
import { openedOffline, registerWorker } from "./register";

function browser(isSecureContext: boolean) {
  const register = vi.fn(() => Promise.resolve({} as ServiceWorkerRegistration));
  const navigator = { serviceWorker: { register } } as unknown as Navigator;
  return { where: { isSecureContext, navigator }, register };
}

describe("the service worker", () => {
  it("is registered at a secure address, for the whole client", () => {
    const { where, register } = browser(true);
    expect(registerWorker(where)).toBe(true);
    expect(register).toHaveBeenCalledWith("/sw.js", { scope: "/", updateViaCache: "none" });
  });

  it("isn't at a plain HTTP address", () => {
    const { where, register } = browser(false);
    expect(registerWorker(where)).toBe(false);
    expect(register).not.toHaveBeenCalled();
  });

  it("isn't where the browser has none", () => {
    expect(registerWorker({ isSecureContext: true, navigator: {} as Navigator })).toBe(false);
  });

  it("says when it opened the page offline", () => {
    const root = document.createElement("html");
    expect(openedOffline(root)).toBe(false);
    root.setAttribute("data-offline", "");
    expect(openedOffline(root)).toBe(true);
  });
});

describe("the server answering again", () => {
  const json = (body: unknown, status = 200) =>
    Promise.resolve(new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } }));

  it("is Bosh's own answer", async () => {
    expect(await reachable(() => json({ version: "0.4.0", name: null }))).toBe(true);
  });

  it("isn't a proxy's error, a portal's page, or no answer", async () => {
    expect(await reachable(() => json({ version: "0.4.0" }, 502))).toBe(false);
    expect(await reachable(() => Promise.resolve(new Response("<html>Welcome aboard</html>")))).toBe(false);
    expect(await reachable(() => json({ ok: true }))).toBe(false);
    expect(await reachable(() => Promise.reject(new TypeError("Failed to fetch")))).toBe(false);
  });
});

describe("opened offline", () => {
  it("says it can't reach the server, and goes on once it answers", async () => {
    let answers = false;
    const goOn = vi.fn();
    render(<OfflinePage ask={async () => answers} onGoOn={goOn} />);
    expect(await screen.findByRole("heading", { level: 1, name: "No downloads on this device" })).toBeTruthy();
    expect(screen.getByRole("status").textContent).toContain("Can't reach the server.");
    expect(screen.queryByRole("navigation")).toBeNull();

    answers = true;
    await act(() => userEvent.click(screen.getByRole("button", { name: "Try now" })));
    expect(await screen.findByText("Connected again.")).toBeTruthy();
    // Still on this page until asked to go on.
    expect(screen.getByRole("heading", { level: 1 })).toBeTruthy();
    await userEvent.click(screen.getByRole("button", { name: "Continue" }));
    expect(goOn).toHaveBeenCalled();
  });
});
