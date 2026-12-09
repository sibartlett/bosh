import { describe, expect, it, vi } from "vitest";
import { openedOffline, registerWorker } from "./register";

function browser(isSecureContext: boolean) {
  const register = vi.fn(() => Promise.resolve({} as ServiceWorkerRegistration));
  const navigator = { serviceWorker: { register } } as unknown as Navigator;
  return { where: { isSecureContext, navigator }, register };
}

describe("the service worker", () => {
  it("is registered at a secure address, for the whole client", () => {
    const { where, register } = browser(true);
    registerWorker(where);
    expect(register).toHaveBeenCalledWith("/sw.js", { scope: "/", updateViaCache: "none" });
  });

  it("isn't at a plain HTTP address", () => {
    const { where, register } = browser(false);
    registerWorker(where);
    expect(register).not.toHaveBeenCalled();
  });

  it("isn't where the browser has none", () => {
    expect(() => registerWorker({ isSecureContext: true, navigator: {} as Navigator })).not.toThrow();
  });

  it("says when it opened the page offline", () => {
    const root = document.createElement("html");
    expect(openedOffline(root)).toBe(false);
    root.setAttribute("data-offline", "");
    expect(openedOffline(root)).toBe(true);
  });
});
