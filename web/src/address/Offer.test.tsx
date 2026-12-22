import { act, cleanup, render, screen } from "@testing-library/react";
import { MemoryRouter } from "react-router";
import { afterEach, expect, test, vi } from "vitest";
import type { Me } from "../api";
import { me, serve, start } from "../testing";
import { AddressOffer, signedInAtHome } from "./Offer";

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
});

test("a phone sign-in at home offers setup to the owner, with Escape to dismiss", async () => {
  vi.stubGlobal("navigator", { ...navigator, userAgent: "iPhone" });
  const sent = serve({ "POST /api/v1/network/address/offer": () => ({ status: 200, body: true }) });
  const owner = { ...me, server: { home: true } } as Me;
  signedInAtHome(owner);
  render(
    <MemoryRouter>
      <AddressOffer me={owner} />
    </MemoryRouter>,
  );
  await screen.findByRole("dialog", { name: "Watch away from home too?" });
  expect(sent[0]?.body).toBe("phone");
  expect(document.activeElement).toBe(screen.getByRole("button", { name: "Set up an address" }));
  act(() => void screen.getByRole("dialog").dispatchEvent(new Event("cancel", { cancelable: true })));
  expect(screen.queryByRole("dialog")).toBeNull();
});

test("an administrator cannot claim the owner’s prompt", () => {
  const sent = serve({});
  const admin = { ...me, profile: { ...me.profile, role: "administrator" } } as Me;
  render(
    <MemoryRouter>
      <AddressOffer me={admin} occasion="quick" />
    </MemoryRouter>,
  );
  expect(sent).toHaveLength(0);
});

test("a phone sign-in isn't offered setup until a profile is chosen", async () => {
  vi.stubGlobal("navigator", { ...navigator, userAgent: "iPhone" });
  vi.stubGlobal("scrollTo", vi.fn());
  const owner = { ...me, server: { home: true } } as Me;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: owner }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/account/profiles": () => ({ status: 200, body: [] }),
    "POST /api/v1/network/address/offer": () => ({ status: 200, body: true }),
  });
  signedInAtHome(owner);
  start("/profiles");
  await screen.findByRole("heading", { name: /watching/i });
  expect(sent.some((s) => s.route.endsWith("/address/offer"))).toBe(false);
  cleanup();
  start("/");
  expect(await screen.findByRole("dialog", { name: "Watch away from home too?" })).toBeTruthy();
});
