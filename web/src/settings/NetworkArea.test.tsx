import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { me, serve, start, type Handler } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

const status = { casting: false, reachable: true, docker_bridge: false };
const den = {
  id: "d1",
  device: "cast:9f8e",
  name: "Den TV",
  protocol: "cast",
  model: "Chromecast",
  address: "192.0.2.20:8009",
};
const pairing = { device_id: "aabbccddeeff", name: "Living room", paired: 1_795_000_000_000 };

function signedIn(more: Record<string, Handler> = {}) {
  return serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/network/settings": () => ({ status: 200, body: status }),
    "GET /api/v1/network/devices": () => ({ status: 200, body: [] }),
    "GET /api/v1/network/proxies": () => ({
      status: 200,
      body: { set_by: null, changes: true, owner: "Sam", proxies: [], suggested: null, you: null },
    }),
    "GET /api/v1/network/airplay-pairings": () => ({ status: 200, body: [] }),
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
});

test("casting turns on from its switch, and says why devices can't reach the server", async () => {
  const sent = signedIn({
    "GET /api/v1/network/settings": () => ({ status: 200, body: { ...status, reachable: false, docker_bridge: true } }),
    "PATCH /api/v1/network/settings": (body) => ({
      status: 200,
      body: { ...status, ...(body as object), reachable: false, docker_bridge: true },
    }),
  });
  start("/settings/network");
  const toggle = await screen.findByRole("switch", { name: /Cast to TVs on this network/ });
  expect(screen.getByText("Devices can't reach Bosh.")).toBeTruthy();
  expect(screen.getByText(/without the host's network/)).toBeTruthy();
  await userEvent.click(toggle);
  await waitFor(() =>
    expect(sent.filter((s) => s.route === "PATCH /api/v1/network/settings").map((s) => s.body)).toEqual([
      { casting: true },
    ]),
  );
  expect(await screen.findByText(/Casting on\. Saved\./)).toBeTruthy();
});

test("a device is added by address, says why one isn't, and is forgotten after asking", async () => {
  let devices: unknown[] = [];
  const sent = signedIn({
    "GET /api/v1/network/devices": () => ({ status: 200, body: devices }),
    "POST /api/v1/network/devices": (body) => {
      if ((body as { address: string }).address === "8.8.8.8")
        return {
          status: 422,
          body: {
            code: "invalid",
            message: "Check the address.",
            details: { fields: { address: "Not an address of a local network." } },
          },
        };
      devices = [den];
      return { status: 200, body: den };
    },
    "DELETE /api/v1/network/devices/d1": () => {
      devices = [];
      return { status: 204 };
    },
  });
  start("/settings/network");
  const field = await screen.findByLabelText("IP address");
  const add = () => within(field.closest("section") as HTMLElement).getByRole("button", { name: "Add" });
  await userEvent.click(add());
  expect(await screen.findByText("Enter the device's IP address.")).toBeTruthy();
  await userEvent.type(field, "8.8.8.8");
  await userEvent.click(add());
  expect(await screen.findByText("Not an address of a local network.")).toBeTruthy();
  await userEvent.clear(field);
  await userEvent.type(field, "192.0.2.20");
  await userEvent.click(add());
  expect(await screen.findByText("192.0.2.20:8009")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Forget Den TV" }));
  const dialog = await screen.findByRole("dialog", { name: "Forget Den TV?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Forget the device" }));
  await waitFor(() => expect(sent.some((s) => s.route === "DELETE /api/v1/network/devices/d1")).toBe(true));
  await waitFor(() => expect(screen.queryByText("192.0.2.20:8009")).toBeNull());
});

test("an AirPlay pairing is listed without its keys and forgotten after asking", async () => {
  const sent = signedIn({
    "GET /api/v1/network/airplay-pairings": () => ({ status: 200, body: [pairing] }),
    "DELETE /api/v1/network/airplay-pairings/aabbccddeeff": () => ({ status: 204 }),
  });
  start("/settings/network");
  expect(await screen.findByText("Living room")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Forget Living room" }));
  const dialog = await screen.findByRole("dialog", { name: "Forget the pairing with Living room?" });
  await userEvent.click(within(dialog).getByRole("button", { name: "Forget the pairing" }));
  await waitFor(() =>
    expect(sent.some((s) => s.route === "DELETE /api/v1/network/airplay-pairings/aabbccddeeff")).toBe(true),
  );
  expect(await screen.findByText(/None yet/)).toBeTruthy();
});
