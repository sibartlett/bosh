import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import { act, cleanup, renderHook, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { me, serve, settled, start, type Handler } from "../testing";
import { proxiesInBarQuery, proxiesQuery, useProxies } from "./proxies";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

type Proxy = {
  network: string;
  place: string;
  prefix: number | null;
  ipv6: boolean;
  last_request: number | null;
  home_if_removed: boolean;
  confirmed: { by: string | null; at: number } | null;
};

const loopback: Proxy = {
  network: "127.0.0.1",
  place: "this_computer",
  prefix: null,
  ipv6: false,
  last_request: null,
  home_if_removed: false,
  confirmed: null,
};
const docker: Proxy = {
  network: "172.18.0.0/16",
  place: "private",
  prefix: 16,
  ipv6: false,
  last_request: Date.now() - 3 * 60_000,
  home_if_removed: false,
  confirmed: null,
};
const base = {
  set_by: null as string | null,
  changes: true,
  owner: "Sam",
  proxies: [] as Proxy[],
  suggested: null as { address: string; place: string } | null,
  you: {
    client: { address: "127.0.0.1", place: "this_computer" },
    untrusted: false,
    through: null as { address: string; place: string } | null,
  },
};

function signedIn(proxies: Handler, more: Record<string, Handler> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/network/settings": () => ({
      status: 200,
      body: { casting: false, reachable: true, docker_bridge: false },
    }),
    "GET /api/v1/network/devices": () => ({ status: 200, body: [] }),
    "GET /api/v1/network/airplay-pairings": () => ({ status: 200, body: [] }),
    "GET /api/v1/network/proxies": proxies,
    ...more,
  });
}

/** The section, once its list is in. */
async function section() {
  const heading = await screen.findByRole("heading", { name: "Reverse proxies" });
  const rp = within(heading.closest("section") as HTMLElement);
  await rp.findByText(/You reach Bosh from/);
  return rp;
}

beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
});

afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("the section leads Network: the list, how this browser is seen, and none at first", async () => {
  signedIn(() => ({ status: 200, body: base }));
  start("/settings/network");
  const rp = await section();
  expect(rp.getByText("None. Each request’s address is the one it arrives from.")).toBeTruthy();
  expect(rp.getByText(/You reach Bosh from/).textContent).toBe("You reach Bosh from 127.0.0.1 (this computer).");
  const headings = screen.getAllByRole("heading", { level: 2 }).map((h) => h.textContent);
  // Bosh's address first, then the proxies.
  expect(headings.slice(0, 2)).toEqual(["Address", "Reverse proxies"]);
});

test("the suggestion is trusted with its button, and the browser is then seen through it", async () => {
  let answer: typeof base = {
    ...base,
    you: { ...base.you, untrusted: true },
    suggested: { address: "127.0.0.1", place: "this_computer" },
  };
  const sent = signedIn(() => ({ status: 200, body: answer }), {
    "POST /api/v1/network/proxies": () => {
      answer = {
        ...base,
        proxies: [{ ...loopback, last_request: Date.now() }],
        you: {
          client: { address: "192.168.1.20", place: "home" },
          untrusted: false,
          through: { address: "127.0.0.1", place: "this_computer" },
        },
      };
      return { status: 200, body: answer };
    },
  });
  start("/settings/network");
  const alert = await screen.findByRole("button", { name: "Notifications, 1 thing needs an administrator" });
  await userEvent.click(alert);
  const link = await screen.findByRole("link", { name: /Requests come through a proxy/ });
  expect(link.getAttribute("href")).toBe("/settings/network#reverse-proxies");
  await userEvent.click(link);
  const rp = within((await screen.findByRole("heading", { name: "Reverse proxies" })).closest("section")!);
  expect(rp.getByText(/so you count as away/).textContent).toContain("through 127.0.0.1");
  expect(rp.getByText(/look like they come through a proxy/).textContent).toBe(
    "Requests from 127.0.0.1 (this computer) look like they come through a proxy.",
  );
  // What trusting it means is said beside it.
  expect(rp.getByText(/^Trust it only if you run a proxy there\. Bosh believes/)).toBeTruthy();
  expect(rp.getByRole("link", { name: /how to tell if it’s yours/ })).toBeTruthy();
  await userEvent.click(rp.getByRole("button", { name: "Trust 127.0.0.1" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/network/proxies").map((s) => s.body)).toEqual([
      { add: "127.0.0.1", internet: false },
    ]),
  );
  await waitFor(() =>
    expect(rp.getByText(/You reach Bosh from/).textContent).toBe(
      "You reach Bosh from 192.168.1.20 (home network), through 127.0.0.1 (this computer).",
    ),
  );
  expect(screen.queryByRole("button", { name: "Notifications, 1 thing needs an administrator" })).toBeNull();
  expect(rp.queryByRole("button", { name: /^Trust/ })).toBeNull();
  expect(rp.getByText(/This computer · Last request just now/)).toBeTruthy();
  expect(await screen.findByText(/Trusted 127\.0\.0\.1\. Requests through it now show/)).toBeTruthy();
});

test("a suggestion on the internet may be a service the owner put in front of Bosh", async () => {
  signedIn(() => ({
    status: 200,
    body: { ...base, suggested: { address: "203.0.113.20", place: "internet", gateway: false } },
  }));
  start("/settings/network");
  const rp = await section();
  expect(
    rp.getByText(/^Trust it only if it’s a proxy you run, or a service you’ve put in front of Bosh\. Bosh believes/),
  ).toBeTruthy();
  expect(rp.queryByText(/Bosh runs in Docker/)).toBeNull();
  expect(rp.getByRole("button", { name: "Trust 203.0.113.20" })).toBeTruthy();
});

test("Docker's gateway isn't trusted with one press: the guide says how to tell", async () => {
  signedIn(() => ({
    status: 200,
    body: { ...base, suggested: { address: "172.18.0.1", place: "private", gateway: true } },
  }));
  start("/settings/network");
  const rp = await section();
  expect(rp.getByText(/look like they come through a proxy/)).toBeTruthy();
  expect(rp.getByRole("link", { name: /how to tell if it’s yours/ }).getAttribute("href")).toBe(
    "https://bosh.media/docs/managing-your-server/away-from-home/#trust-the-proxy",
  );
  expect(rp.queryByRole("button", { name: /^Trust/ })).toBeNull();
  // It can still be added by someone who knows it's theirs.
  expect(rp.getByLabelText("Add an address or network")).toBeTruthy();
});

test("a refusal of the suggestion says why beside it", async () => {
  signedIn(() => ({ status: 200, body: { ...base, suggested: { address: "127.0.0.1", place: "this_computer" } } }), {
    "POST /api/v1/network/proxies": () => ({
      status: 422,
      body: {
        code: "invalid",
        message: "Check the fields.",
        details: { fields: { add: "The list holds 64 at most. Remove one first." } },
      },
    }),
  });
  start("/settings/network");
  const rp = await section();
  await userEvent.click(rp.getByRole("button", { name: "Trust 127.0.0.1" }));
  expect(await rp.findByText("The list holds 64 at most. Remove one first.")).toBeTruthy();
});

test("a refusal says why on the field and keeps what was typed", async () => {
  signedIn(() => ({ status: 200, body: base }), {
    "POST /api/v1/network/proxies": () => ({
      status: 422,
      body: {
        code: "invalid",
        message: "Check the field.",
        details: { fields: { add: "198.0.0.0/8 covers about 17 million addresses on the internet." } },
      },
    }),
  });
  start("/settings/network");
  const rp = await section();
  const field = rp.getByLabelText("Add an address or network");
  await userEvent.type(field, "198.0.0.0/8");
  await userEvent.click(rp.getByRole("button", { name: "Add" }));
  expect(await rp.findByText("198.0.0.0/8 covers about 17 million addresses on the internet.")).toBeTruthy();
  expect((field as HTMLInputElement).value).toBe("198.0.0.0/8");
  await userEvent.clear(field);
  await userEvent.click(rp.getByRole("button", { name: "Add" }));
  expect(await rp.findByText("Type an address or a network.")).toBeTruthy();
});

test("an address on the internet is asked again, then sent confirmed", async () => {
  let answer = base;
  const sent = signedIn(() => ({ status: 200, body: answer }), {
    "POST /api/v1/network/proxies": (body) => {
      if (!(body as { internet: boolean }).internet)
        return {
          status: 409,
          body: {
            code: "on_the_internet",
            message: "Trusting an address on the internet needs confirming.",
            details: { networks: ["203.0.113.80"] },
          },
        };
      answer = {
        ...base,
        proxies: [
          { ...loopback, network: "203.0.113.80", place: "internet", confirmed: { by: "Sam", at: Date.now() } },
        ],
      };
      return { status: 200, body: answer };
    },
  });
  start("/settings/network");
  const rp = await section();
  await userEvent.type(rp.getByLabelText("Add an address or network"), "203.0.113.80");
  await userEvent.click(rp.getByRole("button", { name: "Add" }));
  const dialog = await screen.findByRole("dialog", { name: "Trust 203.0.113.80, an address on the internet?" });
  expect(document.activeElement?.textContent).toBe("Cancel");
  await userEvent.click(within(dialog).getByRole("button", { name: "Trust 203.0.113.80" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "POST /api/v1/network/proxies").map((s) => s.body)).toEqual([
      { add: "203.0.113.80", internet: false },
      { add: "203.0.113.80", internet: true },
    ]),
  );
  expect(await rp.findByText(/On the internet, confirmed by Sam on/)).toBeTruthy();
});

test("a proxy in use asks before it's removed; an unused one goes at once", async () => {
  let answer = { ...base, proxies: [loopback, docker] };
  const sent = signedIn(() => ({ status: 200, body: answer }), {
    "DELETE /api/v1/network/proxies": (_body, url) => {
      const network = url.searchParams.get("network");
      answer = { ...answer, proxies: answer.proxies.filter((p) => p.network !== network) };
      return { status: 200, body: answer };
    },
  });
  start("/settings/network");
  const rp = await section();
  expect(rp.getByText("Private network, 65,536 addresses · Last request 3 minutes ago")).toBeTruthy();
  await userEvent.click(rp.getByRole("button", { name: "Remove 172.18.0.0/16" }));
  const dialog = await screen.findByRole("dialog", { name: "Stop trusting 172.18.0.0/16?" });
  expect(dialog.textContent).toContain("seems to be at 172.18.0.0/16 (private network).");
  expect(within(dialog).queryByText(/counts as home/)).toBeNull();
  await userEvent.click(within(dialog).getByRole("button", { name: "Stop trusting 172.18.0.0/16" }));
  await userEvent.click(await rp.findByRole("button", { name: "Remove 127.0.0.1" }));
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "DELETE /api/v1/network/proxies").map((s) => s.url.search)).toEqual([
      "?network=172.18.0.0%2F16",
      "?network=127.0.0.1",
    ]),
  );
  expect(await rp.findByText("None. Each request’s address is the one it arrives from.")).toBeTruthy();
});

test("removing a proxy that would leave everyone through it at home says so first", async () => {
  const silent = { ...loopback, last_request: Date.now(), home_if_removed: true };
  signedIn(() => ({ status: 200, body: { ...base, proxies: [silent, docker] } }));
  start("/settings/network");
  const rp = await section();
  await userEvent.click(rp.getByRole("button", { name: "Remove 127.0.0.1" }));
  const dialog = await screen.findByRole("dialog", { name: "Stop trusting 127.0.0.1?" });
  // Read out with the question.
  expect(document.getElementById(dialog.getAttribute("aria-describedby") ?? "")?.textContent).toMatch(
    /so everyone through it then counts as home, even when they’re away\.$/,
  );
});

test("set by the configuration, the list is read-only and names where", async () => {
  for (const [set_by, line, where] of [
    ["file", "Set in bosh.toml, as trusted_proxies.", "trusted_proxies in bosh.toml"],
    ["environment", "Set by BOSH_TRUSTED_PROXIES in the server’s environment.", "BOSH_TRUSTED_PROXIES"],
    ["flag", "Set by --trusted-proxies where Bosh is started.", "--trusted-proxies"],
  ] as const) {
    signedIn(() => ({
      status: 200,
      body: {
        ...base,
        set_by,
        changes: false,
        proxies: [loopback],
        suggested: { address: "192.168.1.2", place: "home" },
      },
    }));
    start("/settings/network");
    const rp = await section();
    expect(rp.getByText((_, el) => el?.tagName === "SPAN" && el.textContent === line)).toBeTruthy();
    expect(rp.queryByRole("button", { name: /Remove/ })).toBeNull();
    expect(rp.queryByLabelText("Add an address or network")).toBeNull();
    expect(rp.queryByRole("button", { name: /^Trust/ })).toBeNull();
    expect(rp.getByText(/To trust it, add it to/).textContent).toBe(
      `To trust it, add it to ${where}. Then restart Bosh.`,
    );
    cleanup();
    forgetShellShown();
  }
});

test("another administrator reads the list, and is told who changes it", async () => {
  signedIn(
    () => ({
      status: 200,
      body: { ...base, changes: false, proxies: [loopback], suggested: { address: "192.168.1.2", place: "home" } },
    }),
    { "GET /api/v1/me": () => ({ status: 200, body: { ...me, profile: { ...me.profile, role: "administrator" } } }) },
  );
  start("/settings/network");
  const rp = await section();
  expect(screen.queryByRole("button", { name: /needs an administrator/ })).toBeNull();
  expect(rp.getByText("Only Sam, the owner, changes these.")).toBeTruthy();
  expect(rp.getByText("Sam, the owner, can trust it here.")).toBeTruthy();
  expect(rp.queryByText(/Trust it only if/)).toBeNull();
  expect(rp.queryByRole("button", { name: /Remove|^Trust/ })).toBeNull();
  expect(rp.queryByLabelText("Add an address or network")).toBeNull();
});

test("the page left open shows what the top bar's check found", async () => {
  serve({});
  const client = new QueryClient({ defaultOptions: { queries: { staleTime: Infinity } } });
  client.setQueryData(proxiesQuery.queryKey, base, { updatedAt: 1000 });
  const { result } = renderHook(useProxies, {
    wrapper: ({ children }) => <QueryClientProvider client={client}>{children}</QueryClientProvider>,
  });
  const suggested = { address: "192.168.1.2", place: "home_network" };
  act(() => void client.setQueryData(proxiesInBarQuery.queryKey, { ...base, suggested }, { updatedAt: 2000 }));
  await waitFor(() => expect(result.current.data?.suggested).toEqual(suggested));
  // Not an older answer over a change made since.
  act(() => void client.setQueryData(proxiesQuery.queryKey, base, { updatedAt: 3000 }));
  await waitFor(() => expect(result.current.data?.suggested).toBeNull());
  await settled(client);
  expect(result.current.data?.suggested).toBeNull();
});
