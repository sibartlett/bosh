// Settings → Network → Address, Network's summary of it, and the phone's
// check page (specs/remote.md#one-address).
import { act, cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../../ahead";
import { takeUp } from "../../askedAs";
import { forgetShellShown } from "../../shell/Shell";
import { me, serve, settled, start, type Handler } from "../../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

const NOW = Date.now();

const homeOnly = {
  way: "home",
  changes: true,
  owner: "Sam",
  local: "http://192.168.1.10:2674",
  browser: { at: "home", address: "192.168.1.20" },
};
const proxy = {
  ...homeOnly,
  way: "proxy",
  name: "bosh.example.com",
  url: "https://bosh.example.com",
};

/** A proxy Bosh noticed and doesn't trust, and what one on the internet and Docker's gateway look like. */
const nearby = { address: "192.168.1.5", place: "home", gateway: false };
const internet = { address: "203.0.113.20", place: "internet", gateway: false };
const gateway = { address: "172.18.0.1", place: "private", gateway: true };
const list = { set_by: null, changes: true, owner: "Sam", proxies: [], suggested: null, you: null };
const proxies = (more: object) => ({
  "GET /api/v1/network/proxies": () => ({ status: 200, body: { ...list, ...more } }),
});
const code = {
  id: "abc",
  code: "KQ7-4F2",
  opened_at: NOW,
  until: NOW + 10 * 60_000,
  phase: "waiting",
  link: "https://bosh.example.com/away-check#abc.key",
  page: "https://bosh.example.com/away-check",
  again: false,
};
/** A phone came through `nearby`: its check is still open. */
const hidden = {
  ...proxy,
  open: { ...code, phase: "through_proxy" },
  untrusted: nearby,
  away: { outcome: "untrusted_proxy", by: "phone", at: NOW, name: proxy.name, proxy: nearby.address, in_doubt: false },
};
const awaySection = async () =>
  within((await screen.findByRole("heading", { name: "Check from away" })).closest("section") as HTMLElement);
const homeSection = async () =>
  within((await screen.findByRole("heading", { name: "Check from home" })).closest("section") as HTMLElement);

function signedIn(address: Handler, more: Record<string, Handler> = {}, server?: object) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: server ? { ...me, server } : me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/network/settings": () => ({
      status: 200,
      body: { casting: false, reachable: true, docker_bridge: false },
    }),
    "GET /api/v1/network/devices": () => ({ status: 200, body: [] }),
    "GET /api/v1/network/airplay-pairings": () => ({ status: 200, body: [] }),
    "GET /api/v1/network/proxies": () => ({
      status: 200,
      body: { set_by: null, changes: true, owner: "Sam", proxies: [], suggested: null, you: null },
    }),
    "GET /api/v1/network/address": address,
    ...more,
  });
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
  window.history.replaceState(null, "", "/");
});

test("Home only: the owner picks a reverse proxy, types its name, and confirms putting the sign-in on the internet", async () => {
  let view: object = homeOnly;
  const sent = signedIn(() => ({ status: 200, body: view }), {
    "PUT /api/v1/network/address": (body) => {
      view = { ...proxy, ...(body as object) };
      return { status: 200, body: view };
    },
  });
  start("/settings/network/address");
  expect(await screen.findByRole("heading", { name: "Only at home" })).toBeTruthy();
  expect(screen.getByText("http://192.168.1.10:2674")).toBeTruthy();
  await userEvent.click(screen.getByRole("radio", { name: /A reverse proxy with a domain/ }));
  const field = screen.getByLabelText("Bosh’s address");
  await userEvent.type(field, "192.168.1.10");
  await userEvent.click(screen.getByRole("button", { name: "Use this address" }));
  expect(await screen.findByText(/An IP address has no certificate/)).toBeTruthy();
  await userEvent.clear(field);
  await userEvent.type(field, "https://Bosh.Example.com/");
  await userEvent.click(screen.getByRole("button", { name: "Use this address" }));
  const dialog = await screen.findByRole("dialog", { name: "Put Bosh’s sign-in on the internet at bosh.example.com?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Use bosh.example.com" }));
  expect(await screen.findByRole("heading", { name: "Use bosh.example.com at home and away" })).toBeTruthy();
  expect(sent.find((s) => s.route === "PUT /api/v1/network/address")?.body).toEqual({
    way: "proxy",
    name: "bosh.example.com",
  });
  // Both checks now apply.
  expect(screen.getByRole("heading", { name: "Check from away" })).toBeTruthy();
  expect(screen.getByRole("heading", { name: "Check from home" })).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Check from this browser" }));
  expect(await screen.findByText(/Reload it, then check again/)).toBeTruthy();
  expect(sent.some((s) => s.route.endsWith("/home-check"))).toBe(false);
});

test("another administrator reads the address and runs the checks, but doesn't change it", async () => {
  signedIn(() => ({ status: 200, body: { ...proxy, changes: false } }));
  start("/settings/network/address");
  expect(await screen.findByText("Only Sam, the owner, changes this.")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Change how it’s reached…" })).toBeNull();
  expect(screen.getByRole("button", { name: "Check from a phone" })).toBeTruthy();
});

test("an address the server's environment sets is checked but not changed, even by the owner", async () => {
  signedIn(() => ({ status: 200, body: { ...proxy, set_by: "environment", changes: false } }));
  start("/settings/network/address");
  const line = await screen.findByText(/^Set by/);
  expect(line.textContent).toBe("Set by BOSH_ADDRESS and BOSH_ADDRESS_WAY in the server’s environment.");
  expect(screen.queryByText(/the owner, changes this/)).toBeNull();
  expect(screen.queryByRole("button", { name: "Change how it’s reached…" })).toBeNull();
  expect(screen.getByRole("button", { name: "Check from a phone" })).toBeTruthy();
});

test("who trusts the proxy isn't said until the server says it", async () => {
  const view = {
    ...proxy,
    set_by: "environment",
    changes: false,
    home: { at: NOW, outcome: "proxy", name: proxy.name, proxy: "172.18.0.1", long_way: [] },
    home_proxy: { address: "172.18.0.1", place: "private", gateway: false },
  };
  signedIn(() => ({ status: 200, body: view }), {
    "GET /api/v1/network/proxies": () => ({ status: 500, body: {} }),
  });
  start("/settings/network/address");
  expect(await screen.findByRole("button", { name: "Try again" }, { timeout: 5000 })).toBeTruthy();
  expect(screen.queryByText(/your proxy\?/)).toBeNull();
  expect(screen.queryByText(/the owner, can trust/)).toBeNull();
  // Set in the environment too: where to add it, as nobody trusts it here.
  cleanup();
  signedIn(() => ({ status: 200, body: view }), {
    "GET /api/v1/network/proxies": () => ({
      status: 200,
      body: { set_by: "environment", changes: false, owner: "Sam", proxies: [], suggested: null, you: null },
    }),
  });
  start("/settings/network/address");
  expect(await screen.findByText("BOSH_TRUSTED_PROXIES")).toBeTruthy();
  expect(screen.queryByRole("button", { name: /^Trust / })).toBeNull();
  expect(screen.queryByText(/the owner, can trust/)).toBeNull();
});

test("a proxy Bosh doesn't trust is asked about before a phone is, and checking is still offered", async () => {
  const sent = signedIn(() => ({ status: 200, body: { ...proxy, untrusted: nearby } }), {
    "POST /api/v1/network/address/away-check": () => ({ status: 200, body: { ...proxy, open: code } }),
  });
  start("/settings/network/address");
  const away = await awaySection();
  expect(away.getByText("Not checked")).toBeTruthy();
  expect(away.getByText("Requests come through a proxy Bosh doesn’t trust")).toBeTruthy();
  const from = away.getByText((_, el) => el?.tagName === "SMALL" && /^From 192\.168\.1\.5 \(/.test(el.textContent));
  expect(from).toBeTruthy();
  expect(await away.findByText(/^Until it’s trusted, every phone/)).toBeTruthy();
  expect(away.getByText(/^Trust it only if you run a proxy there\. Bosh believes/)).toBeTruthy();
  expect(away.getByRole("link", { name: /how to tell if it’s yours/ }).getAttribute("href")).toBe(
    "https://bosh.media/docs/managing-your-server/away-from-home/#trust-the-proxy",
  );
  expect(away.getByRole("button", { name: "Trust 192.168.1.5" })).toBeTruthy();
  expect(away.getByText("If it isn’t your proxy, you can still check from a phone.")).toBeTruthy();
  await userEvent.click(away.getByRole("button", { name: "Check from a phone" }));
  expect(await screen.findByText("KQ7-4F2")).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/network/address/away-check")?.body).toEqual({ force: false });
});

test("a phone through that proxy is a caution, and trusting shows the same code again", async () => {
  let view: object = hidden;
  const sent = signedIn(() => ({ status: 200, body: view }), {
    "POST /api/v1/network/proxies": () => ({ status: 200, body: list }),
    "POST /api/v1/network/address/away-check/again": () => {
      view = { ...proxy, open: { ...code, again: true } };
      return { status: 200, body: view };
    },
  });
  start("/settings/network/address");
  const away = await awaySection();
  expect(away.getByText("The phone came through a proxy Bosh doesn’t trust")).toBeTruthy();
  expect(away.getByText("Not checked")).toBeTruthy();
  expect(away.queryByText("Failed")).toBeNull();
  // The code whose phone came is still open, but the caution stands in its place.
  expect(away.queryByText("KQ7-4F2")).toBeNull();
  expect(away.getByText(/^A phone tried today/)).toBeTruthy();
  expect(away.getByRole("button", { name: "Check again" })).toBeTruthy();
  await userEvent.click(await away.findByRole("button", { name: "Trust 192.168.1.5" }));
  expect(await away.findByText("KQ7-4F2")).toBeTruthy();
  expect(away.getByText("Turn Wi-Fi off on the phone and press Check again there, or scan this.")).toBeTruthy();
  expect(away.getByText("Trusted 192.168.1.5")).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/network/proxies")?.body).toEqual({
    add: "192.168.1.5",
    internet: false,
  });
  expect(sent.some((s) => s.route === "POST /api/v1/network/address/away-check")).toBe(false);
  // The button went with the question: focus is still in the part it was in, and what happened is read out.
  await waitFor(() => expect(document.activeElement?.id).toBe("away-check"));
  expect(
    await screen.findByText(
      "Trusted 192.168.1.5. Turn Wi-Fi off on the phone and press Check again there, or scan the code showing.",
    ),
  ).toBeTruthy();
});

test("a phone a proxy hid is read out as it comes, and a second one too", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let view: object = { ...proxy, open: code };
  signedIn(() => ({ status: 200, body: view }), proxies({}));
  start("/settings/network/address");
  const cancel = await screen.findByRole("button", { name: "Cancel" });
  cancel.focus();
  view = hidden;
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(
    await screen.findByText("The phone came through a proxy Bosh doesn’t trust. Bosh can’t tell whether it was away."),
  ).toBeTruthy();
  expect(document.activeElement?.id).toBe("away-check");
  // Trusted meanwhile, but it says nothing of the next phone.
  view = {
    ...hidden,
    untrusted: null,
    away: { ...hidden.away, at: NOW + 1000, outcome: "proxy_silent" },
    away_proxy: nearby,
  };
  await act(() => vi.advanceTimersByTimeAsync(2000));
  expect(
    await screen.findByText("Your proxy didn’t say where the phone is. Bosh can’t tell whether it was away."),
  ).toBeTruthy();
  vi.useRealTimers();
});

test("Trust is offered only to the owner, and not for one on the internet or Docker's gateway", async () => {
  // Another administrator.
  signedIn(() => ({ status: 200, body: { ...hidden, changes: false } }), proxies({ changes: false }));
  start("/settings/network/address");
  let away = await awaySection();
  const only = (_: string, el: Element | null) =>
    el?.tagName !== "SPAN" && el?.textContent === "Only Sam, the owner, can trust 192.168.1.5.";
  expect((await away.findAllByText(only)).length).toBeGreaterThan(0);
  expect(away.queryByRole("button", { name: /^Trust / })).toBeNull();
  expect(away.queryByText(/your proxy\?/)).toBeNull();
  // One on the internet.
  cleanup();
  signedIn(() => ({ status: 200, body: { ...hidden, untrusted: internet } }));
  start("/settings/network/address");
  away = await awaySection();
  expect(await away.findByText(/a service you’ve put in front of Bosh/)).toBeTruthy();
  expect(away.getByText(/has many addresses, so add them all/)).toBeTruthy();
  expect(away.getByRole("link", { name: "Reverse proxies" }).getAttribute("href")).toBe(
    "/settings/network#reverse-proxies",
  );
  expect(away.queryByRole("button", { name: /^Trust / })).toBeNull();
  // Docker's gateway, which other connections come from too.
  cleanup();
  signedIn(() => ({ status: 200, body: { ...hidden, untrusted: gateway } }));
  start("/settings/network/address");
  away = await awaySection();
  expect(await away.findByRole("link", { name: /how to tell if it’s yours/ })).toBeTruthy();
  expect(away.getByRole("link", { name: "Reverse proxies" })).toBeTruthy();
  expect(away.queryByRole("button", { name: /^Trust / })).toBeNull();
});

test.each(["environment", "file", "flag"])("a list set by the server's %s says where to add it", async (set_by) => {
  signedIn(() => ({ status: 200, body: hidden }), proxies({ set_by, changes: false }));
  start("/settings/network/address");
  const away = await awaySection();
  const where = { environment: "BOSH_TRUSTED_PROXIES", file: "bosh.toml", flag: "--trusted-proxies" }[set_by]!;
  expect(await away.findByText(where)).toBeTruthy();
  expect(away.queryByRole("button", { name: /^Trust / })).toBeNull();
});

test("a trusted proxy that gave no address is said, with what to set, and nothing to trust", async () => {
  const view = {
    ...hidden,
    untrusted: null,
    away: { ...hidden.away, outcome: "proxy_silent" },
    away_proxy: nearby,
  };
  const sent = signedIn(() => ({ status: 200, body: view }), {
    "POST /api/v1/network/address/away-check/again": () => ({
      status: 200,
      body: { ...proxy, open: { ...code, again: true } },
    }),
  });
  start("/settings/network/address");
  const away = await awaySection();
  expect(away.getByText("Your proxy didn’t say where the phone is")).toBeTruthy();
  expect(away.getByText("X-Forwarded-For").parentElement?.textContent).toBe(
    "Set it to send the phone’s address in X-Forwarded-For, then check again.",
  );
  expect(away.getByText("Not checked")).toBeTruthy();
  expect(away.queryByRole("button", { name: /^Trust / })).toBeNull();
  await userEvent.click(away.getByRole("button", { name: "Check again" }));
  expect(await away.findByText("KQ7-4F2")).toBeTruthy();
  expect(sent.some((s) => s.route === "POST /api/v1/network/address/away-check/again")).toBe(true);
});

test("a browser its trusted proxy says nothing of is a caution too, and may check", async () => {
  let view: object = { ...proxy, browser: { at: "hidden", address: null, place: null } };
  signedIn(() => ({ status: 200, body: view }), {
    "POST /api/v1/network/address/home-check": () => ({
      status: 200,
      body: { nonce: "n1", url: "https://bosh.example.com/.well-known/away-check?nonce=n1" },
    }),
    "GET /.well-known/away-check": () => ({ status: 200, body: {} }),
    "POST /api/v1/network/address/home-check/n1": () => {
      view = {
        ...view,
        home: { outcome: "proxy_silent", at: NOW, name: proxy.name, proxy: nearby.address, long_way: [] },
        home_proxy: nearby,
      };
      return { status: 200, body: view };
    },
  });
  start("/settings/network/address");
  const home = await homeSection();
  expect(home.queryByText(/away from home/)).toBeNull();
  await userEvent.click(home.getByRole("button", { name: "Check from this browser" }));
  expect(await home.findByText("Your proxy didn’t say where this browser is")).toBeTruthy();
  expect(home.getByText("X-Forwarded-For").parentElement?.textContent).toBe(
    "Set it to send this browser’s address in X-Forwarded-For, then check again.",
  );
  expect(home.getByText("Not checked")).toBeTruthy();
  expect(home.queryByText("Failed")).toBeNull();
  expect(home.queryByRole("button", { name: /^Trust / })).toBeNull();
  expect(await screen.findByText("Your proxy didn’t say where this browser is.")).toBeTruthy();
});

test("a pass from before Bosh could tell is in doubt, and one that stands isn't asked over", async () => {
  const passed = { outcome: "passed", by: "phone", at: NOW, name: proxy.name, mbps: 41, in_doubt: true };
  signedIn(() => ({ status: 200, body: { ...proxy, untrusted: nearby, away: passed } }));
  start("/settings/network/address");
  let away = await awaySection();
  expect(away.getByText(/^Last passed today.*, but that phone may have been at home\.$/)).toBeTruthy();
  expect(away.getByText("Not checked")).toBeTruthy();
  expect(away.queryByText("Passed")).toBeNull();
  expect(await away.findByRole("button", { name: "Trust 192.168.1.5" })).toBeTruthy();
  cleanup();
  signedIn(() => ({ status: 200, body: { ...proxy, untrusted: nearby, away: { ...passed, in_doubt: false } } }));
  start("/settings/network/address");
  away = await awaySection();
  expect(away.getByText("Passed")).toBeTruthy();
  expect(away.queryByText(/Bosh doesn’t trust/)).toBeNull();
});

test("a pass in doubt for a trusted proxy that says nothing has no proxy to ask about, only a new check", async () => {
  const passed = { outcome: "passed", by: "phone", at: NOW, name: proxy.name, mbps: 41, in_doubt: true };
  signedIn(() => ({ status: 200, body: { ...proxy, away: passed } }));
  start("/settings/network/address");
  const away = await awaySection();
  expect(away.getByText(/^Last passed today.*, but that phone may have been at home\.$/)).toBeTruthy();
  expect(away.getByText("Not checked")).toBeTruthy();
  expect(away.getByRole("button", { name: "Check from a phone" })).toBeTruthy();
  expect(away.queryByText("What was checked")).toBeNull();
});

test("one proxy that hides both checks is asked about once, and trusting it checks from home again", async () => {
  let view: object = {
    ...hidden,
    home: { outcome: "proxy", at: NOW, name: proxy.name, proxy: nearby.address, long_way: [] },
    home_proxy: nearby,
  };
  const sent = signedIn(() => ({ status: 200, body: view }), {
    "POST /api/v1/network/proxies": () => ({ status: 200, body: list }),
    "POST /api/v1/network/address/away-check/again": () => {
      view = { ...proxy, open: { ...code, again: true } };
      return { status: 200, body: view };
    },
    "POST /api/v1/network/address/home-check": () => ({
      status: 200,
      body: { nonce: "n1", url: "https://bosh.example.com/.well-known/away-check?nonce=n1" },
    }),
    "GET /.well-known/away-check": () => ({ status: 200, body: {} }),
    "POST /api/v1/network/address/home-check/n1": () => ({
      status: 200,
      body: { ...view, home: { outcome: "passed", at: NOW, name: proxy.name, from: "192.168.1.20", long_way: [] } },
    }),
  });
  start("/settings/network/address");
  const home = await homeSection();
  expect(home.getByText("Check from away, above, says what to do.")).toBeTruthy();
  expect(await screen.findAllByRole("button", { name: "Trust 192.168.1.5" })).toHaveLength(1);
  await userEvent.click(screen.getByRole("button", { name: "Trust 192.168.1.5" }));
  await waitFor(() => expect(sent.some((s) => s.route === "POST /api/v1/network/address/home-check/n1")).toBe(true));
  expect(await home.findByText("Passed")).toBeTruthy();
});

test("trusted in Reverse proxies, checking shows the code still open, which the phone has", async () => {
  const sent = signedIn(() => ({ status: 200, body: { ...hidden, untrusted: null, away: null } }), {
    "POST /api/v1/network/address/away-check/again": () => ({
      status: 200,
      body: { ...proxy, open: { ...code, again: true } },
    }),
  });
  start("/settings/network/address");
  const away = await awaySection();
  await userEvent.click(away.getByRole("button", { name: "Check from a phone" }));
  expect(await away.findByText("KQ7-4F2")).toBeTruthy();
  expect(sent.some((s) => s.route === "POST /api/v1/network/address/away-check")).toBe(false);
});

test("trusting a proxy over an old pass looks the name up again before a phone's asked for", async () => {
  const passed = { outcome: "passed", by: "phone", at: NOW, name: proxy.name, mbps: 41, in_doubt: true };
  const sent = signedIn(() => ({ status: 200, body: { ...proxy, untrusted: nearby, away: passed } }), {
    "POST /api/v1/network/proxies": () => ({ status: 200, body: list }),
    "POST /api/v1/network/address/away-check": () => ({ status: 200, body: { ...proxy, open: code } }),
  });
  start("/settings/network/address");
  await userEvent.click(await screen.findByRole("button", { name: "Trust 192.168.1.5" }));
  expect(await screen.findByText("KQ7-4F2")).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/network/address/away-check")?.body).toEqual({ force: false });
});

test("a browser that trusting the proxy shows is away isn't checked from home again", async () => {
  let view: object = {
    ...proxy,
    home: { outcome: "proxy", at: NOW, name: proxy.name, proxy: nearby.address, long_way: [] },
    home_proxy: nearby,
  };
  const sent = signedIn(() => ({ status: 200, body: view }), {
    "POST /api/v1/network/proxies": () => {
      view = { ...proxy, browser: { at: "away", address: "198.51.100.9", place: null } };
      return { status: 200, body: list };
    },
  });
  start("/settings/network/address");
  const home = await homeSection();
  expect(
    home.getByText((_, el) => el?.tagName === "SMALL" && /^Through 192\.168\.1\.5 \(/.test(el.textContent)),
  ).toBeTruthy();
  await userEvent.click(await home.findByRole("button", { name: "Trust 192.168.1.5" }));
  expect(await screen.findByText("Trusted 192.168.1.5.")).toBeTruthy();
  expect(home.getByText(/198\.51\.100\.9/)).toBeTruthy();
  expect(sent.some((s) => s.route.includes("home-check"))).toBe(false);
});

test("a failure goes once a later press works", async () => {
  signedIn(() => ({ status: 200, body: hidden }), {
    "POST /api/v1/network/proxies": () => ({
      status: 409,
      body: { code: "conflict", message: "The list changed. Look again." },
    }),
    "POST /api/v1/network/address/away-check/again": () => ({
      status: 200,
      body: { ...proxy, open: { ...code, again: true } },
    }),
  });
  start("/settings/network/address");
  await userEvent.click(await screen.findByRole("button", { name: "Trust 192.168.1.5" }));
  await screen.findByText("The list changed. Look again.");
  await userEvent.click(screen.getByRole("button", { name: "Check again" }));
  expect(await screen.findByText("KQ7-4F2")).toBeTruthy();
  expect(screen.queryByText("The list changed. Look again.")).toBeNull();
});

test("a slow read from before a code was shown doesn't take it away", async () => {
  let slow: (() => void) | null = null;
  let reads = 0;
  signedIn(
    // Awaited, though its type doesn't say so.
    (() => {
      reads += 1;
      const before = { status: 200, body: proxy };
      if (reads === 2) return new Promise((resolve) => (slow = () => resolve(before)));
      return reads === 1 ? before : { status: 200, body: { ...proxy, open: code } };
    }) as unknown as Handler,
    { "POST /api/v1/network/address/away-check": () => ({ status: 200, body: { ...proxy, open: code } }) },
  );
  const { client } = start("/settings/network/address");
  const button = await screen.findByRole("button", { name: "Check from a phone" });
  await act(async () => void window.dispatchEvent(new Event("visibilitychange")));
  await waitFor(() => expect(slow).toBeTruthy());
  await userEvent.click(button);
  expect(await screen.findByText("KQ7-4F2")).toBeTruthy();
  await act(async () => slow!());
  await settled(client);
  expect(screen.getByText("KQ7-4F2")).toBeTruthy();
});

test("a proxy that couldn't be trusted says why, and the question stays", async () => {
  signedIn(() => ({ status: 200, body: hidden }), {
    "POST /api/v1/network/proxies": () => ({
      status: 409,
      body: { code: "conflict", message: "The list changed. Look again." },
    }),
  });
  start("/settings/network/address");
  await userEvent.click(await screen.findByRole("button", { name: "Trust 192.168.1.5" }));
  expect(await screen.findByText("The list changed. Look again.")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Trust 192.168.1.5" })).toBeTruthy();
});

test("a link among what to do is underlined, not told by its color alone", async () => {
  const away = {
    outcome: "slow",
    by: "phone",
    at: NOW,
    name: proxy.name,
    round_trip_ms: 84,
    mbps: 3.1,
    enough_for: "480p",
  };
  signedIn(() => ({ status: 200, body: { ...proxy, away } }));
  start("/settings/network/address");

  const users = (await awaySection()).getByRole("link", { name: "Users" });
  expect(users.classList.contains("underline")).toBe(true);
});

test("the check from away shows a code, and after two minutes without a phone asks what it showed", async () => {
  const open = {
    id: "abc",
    code: "KQ7-4F2",
    opened_at: NOW - 3 * 60_000,
    until: NOW + 7 * 60_000,
    phase: "waiting",
    link: "https://bosh.example.com/away-check#abc.key",
    page: "https://bosh.example.com/away-check",
  };
  let view: object = { ...proxy, open };
  const sent = signedIn(() => ({ status: 200, body: view }), {
    "POST /api/v1/network/address/away-check/told": () => {
      view = {
        ...proxy,
        away: { outcome: "certificate", by: "told", at: NOW, name: "bosh.example.com" },
      };
      return { status: 200, body: view };
    },
  });
  start("/settings/network/address");
  expect(await screen.findByText("KQ7-4F2")).toBeTruthy();
  expect(screen.getByText("Scan this with a phone on mobile data, with Wi-Fi off.")).toBeTruthy();
  const asked = screen.getByRole("group", { name: "No phone has reached Bosh yet. What did the phone show?" });
  await userEvent.click(within(asked).getByRole("button", { name: "It warned about the certificate" }));
  expect(await screen.findByText(/hasn’t got a certificate for/)).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/network/address/away-check/told")?.body).toEqual({
    shown: "certificate",
  });
});

test("the Tailscale caution explains why this browser counts as away", async () => {
  signedIn(() => ({
    status: 200,
    body: {
      ...proxy,
      way: "tailscale",
      home: {
        outcome: "tailscale",
        at: NOW,
        name: proxy.name,
        from: "100.101.7.20",
        long_way: [],
      },
    },
  }));
  start("/settings/network/address");
  expect(await screen.findByText("Over Tailscale")).toBeTruthy();
  expect(screen.getByText(/so this browser counts as away/)).toBeTruthy();
});

test("the check from home fetches the signed answer, and the long way gets its fixes", async () => {
  let view: object = proxy;
  const sent = signedIn(() => ({ status: 200, body: view }), {
    "POST /api/v1/network/address/home-check": () => ({
      status: 200,
      body: { nonce: "n1", url: "https://bosh.example.com/.well-known/away-check?nonce=n1" },
    }),
    "GET /.well-known/away-check": () => ({ status: 200, body: { address: "bosh.example.com", signature: "x" } }),
    "POST /api/v1/network/address/home-check/n1": () => {
      view = {
        ...proxy,
        home: {
          outcome: "long_way",
          at: NOW,
          name: "bosh.example.com",
          from: "203.0.113.7",
          long_way: [{ device: "Living room TV", at: NOW - 60_000 }],
        },
      };
      return { status: 200, body: view };
    },
  });
  start("/settings/network/address");
  await userEvent.click(await screen.findByRole("button", { name: "Check from this browser" }));
  expect(await screen.findByText("This browser came the long way")).toBeTruthy();
  expect(screen.getByText(/Turn on NAT loopback on your router/)).toBeTruthy();
  expect(sent.find((s) => s.route === "POST /api/v1/network/address/home-check/n1")?.body).toEqual({ reached: true });
});

test("the check from home isn't told as the next profile's, switched in another tab while it ran", async () => {
  const sent = signedIn(() => ({ status: 200, body: proxy }), {
    "POST /api/v1/network/address/home-check": () => ({
      status: 200,
      body: { nonce: "n1", url: "https://bosh.example.com/.well-known/away-check?nonce=n1" },
    }),
    "GET /.well-known/away-check": () => {
      takeUp("another");
      return { status: 200, body: { address: "bosh.example.com", signature: "x" } };
    },
  });
  start("/settings/network/address");
  await userEvent.click(await screen.findByRole("button", { name: "Check from this browser" }));
  await waitFor(() => expect(sent.some((s) => s.route === "GET /.well-known/away-check")).toBe(true));
  expect(await screen.findByRole("button", { name: "Check from this browser" })).toBeTruthy();
  expect(sent.some((s) => s.route.endsWith("/home-check/n1"))).toBe(false);
});

test("a browser away from home can't run the check from home", async () => {
  signedIn(() => ({ status: 200, body: { ...proxy, browser: { at: "away", address: "81.2.69.142" } } }));
  start("/settings/network/address");
  expect(await screen.findByText(/This browser is away from home, at/)).toBeTruthy();
  expect((screen.getByRole("button", { name: "Check from this browser" }) as HTMLButtonElement).disabled).toBe(true);
});

test("Network leads with the address, and copying the one on this network says what it lacks", async () => {
  const writeText = vi.fn(() => Promise.resolve());
  vi.stubGlobal("navigator", { ...navigator, clipboard: { writeText } });
  signedIn(
    () => ({
      status: 200,
      body: { ...proxy, away: { outcome: "unreachable", by: "phone", at: NOW, name: "bosh.example.com" } },
    }),
    {},
    { address: "https://bosh.example.com", local: "http://192.168.1.10:2674" },
  );
  start("/settings/network");
  const heading = await screen.findByRole("heading", { name: "Address" });
  const summary = within(heading.closest("section") as HTMLElement);
  expect(await summary.findByText("A check failed")).toBeTruthy();
  expect(summary.getByText(/At home and away, through a reverse proxy/)).toBeTruthy();
  await userEvent.click(summary.getByRole("button", { name: "Copy the address on this network" }));
  expect(
    await summary.findByText("Copied the address on this network. Downloads and passkeys need Bosh’s address."),
  ).toBeTruthy();
  expect(writeText).toHaveBeenCalledWith("http://192.168.1.10:2674");
});

test("the phone's page checks the signed answer, downloads, and reports", async () => {
  const keys = (await crypto.subtle.generateKey({ name: "Ed25519" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const raw = new Uint8Array(await crypto.subtle.exportKey("raw", keys.publicKey));
  const b64 = (bytes: Uint8Array) =>
    btoa(String.fromCharCode(...bytes))
      .replace(/\+/g, "-")
      .replace(/\//g, "_")
      .replace(/=+$/, "");
  window.history.replaceState(null, "", `/away-check#abc.${b64(raw)}`);
  const host = window.location.host;
  const sent = serve({
    "POST /api/v1/away-check/start": () => ({
      status: 200,
      body: { result: "check", name: "bosh.example.com", id: "abc" },
    }),
    "GET /.well-known/away-check": async (_body, url) => {
      const nonce = url.searchParams.get("nonce") ?? "";
      const message = new TextEncoder().encode(`bosh away-check v1\n${host}\n${nonce}`);
      const signature = new Uint8Array(await crypto.subtle.sign({ name: "Ed25519" }, keys.privateKey, message));
      return { status: 200, body: { address: host, signature: b64(signature) } };
    },
    "GET /api/v1/away-check/abc/download": () => ({ status: 200, raw: "x".repeat(10_000_000) }),
    "GET /Users/Public": () => ({ status: 200, body: [] }),
    "POST /api/v1/away-check/abc/report": () => ({
      status: 200,
      body: { outcome: "passed", mbps: 41, enough_for: "4k" },
    }),
  });
  start("/away-check");
  expect(await screen.findByText("All good.")).toBeTruthy();
  expect(screen.getByText("Bosh’s signature matches")).toBeTruthy();
  const report = sent.find((s) => s.route === "POST /api/v1/away-check/abc/report")?.body as Record<string, unknown>;
  expect(report.signed).toBe(true);
  expect(report.listed).toBe(0);
});

test.each([
  ["through_proxy", true],
  ["proxy_silent", false],
])(
  "the phone's page, answered %s, sends its person to Settings and checks again with the same code",
  async (result, more) => {
    let answered = result;
    const sent = serve({
      "POST /api/v1/away-check/start": () => ({ status: 200, body: { result: answered, name: "bosh.example.com" } }),
    });
    start("/away-check");
    await userEvent.type(await screen.findByLabelText("Code"), "kq7-4f2");
    await userEvent.click(screen.getByRole("button", { name: "Check" }));
    expect(await screen.findByRole("heading", { name: "Bosh can’t tell where this phone is" })).toBeTruthy();
    expect(!!screen.queryByText(/came through a proxy Bosh doesn’t trust/)).toBe(more);
    expect(
      screen.getByText("Go back to Settings, which says what to do. Then turn Wi-Fi off and check again here."),
    ).toBeTruthy();
    answered = "at_home";
    await userEvent.click(screen.getByRole("button", { name: "Check again" }));
    const heading = await screen.findByRole("heading", { name: "This phone is at home" });
    expect(document.activeElement).toBe(heading);
    expect(sent.filter((s) => s.route === "POST /api/v1/away-check/start").map((s) => s.body)).toEqual([
      { check: "KQ7-4F2" },
      { check: "KQ7-4F2" },
    ]);
    expect(sent.some((s) => s.route.includes("download"))).toBe(false);
  },
);

test("the phone's page takes a typed code, and says when the server doesn't know it", async () => {
  const sent = serve({
    "POST /api/v1/away-check/start": () => ({
      status: 404,
      body: { code: "not_found", message: "This check isn't open." },
    }),
  });
  start("/away-check");
  await userEvent.type(await screen.findByLabelText("Code"), "kq7-4f2");
  await userEvent.click(screen.getByRole("button", { name: "Check" }));
  expect(await screen.findByText("This server doesn’t know that code. Check it and try again.")).toBeTruthy();
  expect(screen.getByLabelText("Code")).toBeTruthy();
  await waitFor(() =>
    expect(sent.find((s) => s.route === "POST /api/v1/away-check/start")?.body).toEqual({ check: "KQ7-4F2" }),
  );
});

test("the phone's page at another name for the server sends it to Bosh's address", async () => {
  serve({
    "POST /api/v1/away-check/start": () => ({
      status: 409,
      body: { code: "conflict", message: "This check runs at Bosh's address.", details: { name: "bosh.example.com" } },
    }),
  });
  start("/away-check");
  await userEvent.type(await screen.findByLabelText("Code"), "kq7-4f2");
  await userEvent.click(screen.getByRole("button", { name: "Check" }));
  const link = await screen.findByRole("link", { name: "Open it at bosh.example.com" });
  expect(link.getAttribute("href")).toBe("https://bosh.example.com/away-check");
});

test("a late CSP report replaces the failed connection with the reload hint", async () => {
  const view = { ...proxy, daily: { result: "not_found", at: NOW } };
  signedIn(() => ({ status: 200, body: view }), {
    "POST /api/v1/network/address/home-check": () => ({
      status: 200,
      body: { nonce: "n1", url: "https://bosh.example.com/.well-known/away-check?nonce=n1" },
    }),
    "GET /.well-known/away-check": () => {
      throw new TypeError("Failed to fetch");
    },
    "POST /api/v1/network/address/home-check/n1": () => ({
      status: 200,
      body: { ...view, home: { at: NOW, outcome: "unreachable", long_way: [] } },
    }),
  });
  start("/settings/network/address");
  expect(await screen.findByText(/DNS couldn’t find/)).toBeTruthy();
  await userEvent.click(await screen.findByRole("button", { name: "Check from this browser" }));
  await screen.findByRole("button", { name: "Check again" });
  document.dispatchEvent(
    Object.assign(new Event("securitypolicyviolation"), {
      blockedURI: proxy.url,
      effectiveDirective: "connect-src",
      disposition: "enforce",
    }),
  );
  expect(await screen.findByText(/Reload it, then check again/)).toBeTruthy();
});

test.each([
  ["elsewhere", /pointed somewhere else.*that’s expected/, "text-caution"],
  ["not_found", /DNS couldn’t find/, "text-danger"],
])("a name found %s is said in its own color", async (result, words, color) => {
  signedIn(() => ({ status: 200, body: { ...proxy, daily: { result, at: NOW } } }));
  start("/settings/network/address");
  expect((await screen.findByText(words)).className).toBe(color);
});

test("a name that led elsewhere is asked about again, so a corrected one clears by itself", async () => {
  vi.useFakeTimers({ shouldAdvanceTime: true });
  let result = "elsewhere";
  signedIn(() => ({ status: 200, body: { ...proxy, daily: { result, at: NOW } } }));
  start("/settings/network/address");
  await screen.findByText(/pointed somewhere else/);
  result = "found";
  await act(() => vi.advanceTimersByTimeAsync(5 * 60_000));
  await waitFor(() => expect(screen.queryByText(/pointed somewhere else/)).toBeNull());
  vi.useRealTimers();
});

test("a check this page blocked isn't kept as a failed one", async () => {
  const sent = signedIn(() => ({ status: 200, body: proxy }), {
    "POST /api/v1/network/address/home-check": () => ({
      status: 200,
      body: { nonce: "n1", url: "https://bosh.example.com/.well-known/away-check?nonce=n1" },
    }),
    "GET /.well-known/away-check": () => {
      // The browser says why a moment after the refusal.
      setTimeout(() =>
        document.dispatchEvent(
          Object.assign(new Event("securitypolicyviolation"), {
            blockedURI: proxy.url,
            effectiveDirective: "connect-src",
            disposition: "enforce",
          }),
        ),
      );
      throw new TypeError("Failed to fetch");
    },
  });
  start("/settings/network/address");
  await userEvent.click(await screen.findByRole("button", { name: "Check from this browser" }));
  expect(await screen.findByText(/Reload it, then check again/)).toBeTruthy();
  expect(sent.some((s) => s.route.endsWith("/home-check/n1"))).toBe(false);
});

test("a Tailscale name, which the server doesn't look up, has no Address health", async () => {
  signedIn(() => ({ status: 200, body: { ...proxy, way: "tailscale", name: "bosh.tail1234.ts.net" } }));
  start("/settings/network/address");
  expect(await screen.findByRole("heading", { name: "Check from home" })).toBeTruthy();
  expect(screen.queryByRole("heading", { name: "Address health" })).toBeNull();
});
