// A Downloads row's play (specs/web.md#offline-downloads): as Play does
// (playHere.ts), the stream while Bosh answers at home, else the download
// kept here, away from home too.
import { QueryClient, QueryClientProvider } from "@tanstack/react-query";
import userEvent from "@testing-library/user-event";
import { act, cleanup, render, screen, waitFor, within } from "@testing-library/react";
import { afterEach, expect, test, vi } from "vitest";
import { MemoryRouter } from "react-router";
import { forgetTakenUp, onSwitchedElsewhere, PROFILE, SWITCHED, takeUp } from "../askedAs";
import { deviceId } from "../profile";
import { meQuery } from "../signin/session";
import * as push from "./push";
import * as thisDevice from "./device";
import { me, serve, type Route } from "../testing";
import { forgetCollecting, readHere } from "./collector";
import { RemoveAsk } from "./Control";
import { Downloads } from "./DownloadsPage";
import { forgetStored, keptDownload, stored, storeKept } from "./testing";

vi.mock("./kept", async (actual) => (await import("./testing")).keptInMemory(await actual<typeof import("./kept")>()));

afterEach(() => {
  cleanup();
  vi.restoreAllMocks();
  forgetStored();
  forgetCollecting();
  forgetTakenUp();
  vi.unstubAllGlobals();
});

/** Where Heat's row plays, kept here, with the server saying whether this device is at home. */
async function rowPlays(home: boolean, routes: Record<string, Route> = {}): Promise<string | null> {
  serve({
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: [], others: [] } }),
    "GET /api/v1/devices": () => ({
      status: 200,
      body: { devices: [], may_send: false, may_manage: false, chosen: [] },
    }),
    ...routes,
  });
  const client = new QueryClient({ defaultOptions: { queries: { retry: false } } });
  client.setQueryData(meQuery.queryKey, { ...me, server: { home } });
  storeKept(keptDownload({ work: "w1", title: "Heat" }));
  await readHere(me.profile.id, me.account.id);
  render(
    <QueryClientProvider client={client}>
      <MemoryRouter>
        <main>
          <Downloads online />
        </main>
      </MemoryRouter>
    </QueryClientProvider>,
  );
  const link = await screen.findByRole("link", { name: /Heat/ });
  return link.getAttribute("href");
}

test("at home, with Bosh answering, a row streams", async () => {
  expect(await rowPlays(true)).toBe("/play/w1");
});

test("away from home, a row plays the download kept here", async () => {
  expect(await rowPlays(false)).toBe("/play/w1/downloaded");
});

test("turning off download reminders leaves this browser subscribed to other alerts", async () => {
  vi.spyOn(push, "pushPossible").mockReturnValue(true);
  vi.spyOn(push, "usePushAnswer").mockReturnValue("on");
  const refuse = vi.spyOn(push, "refusePush").mockResolvedValue();
  const both = { bosh: true, push: true };
  const prefs = { kinds: { download_ready: both, requests: both }, summary_at: 540 };
  const put = vi.fn((body: unknown) => ({ status: 200, body }));
  await rowPlays(true, {
    "GET /api/v1/notifications/settings": () => ({ status: 200, body: prefs }),
    "PUT /api/v1/notifications/settings": put,
  });
  await userEvent.click(
    await screen.findByRole("switch", { name: /Notify me when downloads are ready/, checked: true }),
  );
  await waitFor(() =>
    expect(put.mock.calls[0]?.[0]).toEqual({
      ...prefs,
      kinds: { download_ready: { bosh: true, push: false }, requests: both },
    }),
  );
  expect(refuse).not.toHaveBeenCalled();
});

test("several removed are told as the profile that removed them, or not until its next check-in", async () => {
  const kept = ["d1", "d2"].map((id) => keptDownload({ id, work: id }));
  storeKept(...kept);
  const sent = serve({
    // Another tab switches as the first is told.
    "DELETE /api/v1/conversions/d1": () => {
      takeUp("kid");
      return { status: 204 };
    },
  });
  takeUp("p");
  const done = vi.fn();
  render(
    <QueryClientProvider client={new QueryClient()}>
      <RemoveAsk kept={kept} what="season 1" reachable onDone={done} />
    </QueryClientProvider>,
  );
  await userEvent.click(screen.getByRole("button", { name: "Remove 2 downloads" }));
  await waitFor(() => expect(done).toHaveBeenCalled());
  expect(sent.map((s) => [s.route, s.headers.get(PROFILE)])).toEqual([["DELETE /api/v1/conversions/d1", "p"]]);
  expect(stored.kept.get("d2")?.state).toBe("removed");
});

test("a removal that finds another tab switched profile isn't announced to the next one", async () => {
  takeUp(me.profile.id);
  const heard = onSwitchedElsewhere(async () => takeUp("kid", true));
  let asked = false;
  await rowPlays(true, {
    "DELETE /api/v1/conversions/d1": () => {
      asked = true;
      return { status: 409, body: { code: SWITCHED, message: "" } };
    },
  });
  await userEvent.click(screen.getByRole("button", { name: "Remove Heat from this device" }));
  await waitFor(() => expect(asked).toBe(true));
  await act(() => new Promise((done) => setTimeout(done, 50)));
  expect(document.body.textContent).not.toContain("Removed");
  heard();
});

test("one removed here that the server hasn't heard of isn't listed as coming", async () => {
  const removed = keptDownload({ id: "d2", work: "w2", title: "Ronin", state: "removed", have: 0 });
  storeKept(removed);
  const download = { ...removed, device: deviceId(), size: "720p", state: "ready", removing: false };
  await rowPlays(true, {
    "GET /api/v1/conversions": () => ({ status: 200, body: { downloads: [download], others: [] } }),
  });
  await screen.findByRole("link", { name: /Heat/ });
  expect(screen.queryByText("Ronin")).toBeNull();
});

/** This device's failed Ronin, listed while it's `there`, whose Try again answers as `again` does. */
async function failedRow(again: Route, there: () => boolean = () => true) {
  const ronin = { id: "x4", work: "w4", copy: "c4", title: "Ronin", device: deviceId(), size: "720p" };
  await rowPlays(true, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: {
        downloads: there() ? [{ ...ronin, state: "failed", error: "conversion", removing: false }] : [],
        others: [],
      },
    }),
    "POST /api/v1/conversions/x4/again": again,
  });
  return screen.findByRole("button", { name: "Try again" });
}

test("a failed one's Try again can't be pressed twice: the second would ask for one that's gone", async () => {
  let answer = (): void => undefined;
  const answered = new Promise<void>((done) => (answer = done));
  const again = vi.fn(async () => {
    await answered;
    return { status: 201, body: { downloads: [] } };
  });
  const retry = await failedRow(again);
  await userEvent.dblClick(retry);
  expect(retry.getAttribute("aria-disabled")).toBe("true");
  // Focus stays on it, should it be refused.
  expect(document.activeElement).toBe(retry);
  answer();
  await waitFor(() => expect(retry.getAttribute("aria-disabled")).toBe("false"));
  expect(again).toHaveBeenCalledTimes(1);
});

const full = { status: 429, body: { code: "limit_reached", message: "Too many are waiting." } };
const said = () => document.getElementById("announce")!.textContent;

test("why Try again was refused shows in the row, said once, until it's pressed again", async () => {
  let answer = (): void => undefined;
  const answers = [Promise.resolve(), new Promise<void>((done) => (answer = done))];
  const retry = await failedRow(async () => {
    await answers.shift();
    return full;
  });
  const row = within(retry.closest("li")!);
  const failure = row.getByText("The server couldn’t convert it.");
  await userEvent.click(retry);
  const why = await row.findByText("Too many are waiting.");
  // In the failure's place, as it's drawn.
  expect(why.className).toBe(failure.className);
  expect(row.queryByText("The server couldn’t convert it.")).toBeNull();
  // Said by the status region alone: the row's own words aren't live.
  await waitFor(() => expect(said()).toBe("Too many are waiting."));
  expect(why.closest("[role=status], [role=alert], [aria-live]")).toBeNull();
  await userEvent.click(retry);
  expect(row.queryByText("Too many are waiting.")).toBeNull();
  expect(row.getByText("The server couldn’t convert it.")).toBeTruthy();
  answer();
  expect(await row.findByText("Too many are waiting.")).toBeTruthy();
});

test("a download gone as it's asked for again goes from the list, which is only said", async () => {
  let there = true;
  const retry = await failedRow(
    () => {
      there = false;
      return { status: 404, body: { code: "not_found", message: "There's nothing here." } };
    },
    () => there,
  );
  const row = retry.closest("li")!;
  const shown: string[] = [];
  const watch = new MutationObserver(() => shown.push(row.textContent));
  watch.observe(row, { subtree: true, childList: true, characterData: true });
  await userEvent.click(retry);
  await waitFor(() => expect(screen.queryByText("Ronin")).toBeNull());
  watch.disconnect();
  expect(shown.join()).not.toContain("nothing here");
  await waitFor(() => expect(said()).toBe("There's nothing here."));
});

test("a download still listed after a refusal that found nothing says why in its row", async () => {
  // Its film is gone, say.
  const retry = await failedRow(() => ({
    status: 404,
    body: { code: "not_found", message: "There's nothing here." },
  }));
  await userEvent.click(retry);
  expect(await within(retry.closest("li")!).findByText("There's nothing here.")).toBeTruthy();
});

test("cleared, one failed on this device goes, and focus goes to the control nearest it", async () => {
  vi.spyOn(thisDevice, "keepsNone").mockReturnValue(false);
  let there = true;
  const ronin = { id: "x4", work: "w4", copy: "c4", title: "Ronin", device: deviceId(), size: "720p" };
  await rowPlays(true, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      // This device is still to remove what it has of it, which it does as it hears.
      body: {
        downloads: [
          there
            ? { ...ronin, state: "failed", error: "not_allowed", removing: true }
            : { ...ronin, state: "on_device", removing: true },
        ],
        others: [],
      },
    }),
    "DELETE /api/v1/conversions/x4": () => {
      there = false;
      return { status: 204 };
    },
  });
  const clear = await screen.findByRole("button", { name: "Clear Ronin" });
  await userEvent.click(clear);
  await waitFor(() => expect(screen.queryByText("Ronin")).toBeNull());
  await waitFor(() => expect(said()).toBe("Cleared Ronin."));
  // Its section went with it: the control before it on the page.
  const remove = screen.getByRole("button", { name: "Remove Heat from this device" });
  await waitFor(() => expect(document.activeElement).toBe(remove));
});

test("one being cleared ignores another press and Try again, till its row goes; gone already, it's cleared", async () => {
  let answer = () => {};
  const held = () => new Promise<void>((done) => (answer = done));
  const asked: string[] = [];
  let cleared = false;
  await rowPlays(true, {
    "GET /api/v1/conversions": async () => {
      if (cleared) {
        asked.push("list");
        await held();
      }
      const ronin = { id: "x4", work: "w4", copy: "c4", title: "Ronin", device: deviceId(), size: "720p" };
      return { status: 200, body: { downloads: cleared ? [] : [{ ...ronin, state: "failed" }], others: [] } };
    },
    "DELETE /api/v1/conversions/x4": async () => {
      asked.push("clear");
      await held();
      cleared = true;
      return { status: 404, body: { code: "not_found", message: "There's nothing here." } };
    },
    "POST /api/v1/conversions": () => {
      asked.push("again");
      return { status: 201 };
    },
  });
  const clear = await screen.findByRole("button", { name: "Clear Ronin" });
  const again = screen.getByRole("button", { name: "Try again" });
  await userEvent.dblClick(clear);
  await userEvent.click(again);
  await waitFor(() => expect(asked).toEqual(["clear"]));
  answer();
  await waitFor(() => expect(said()).toBe("Cleared Ronin."));
  // Answered, the list still being read.
  await waitFor(() => expect(asked).toEqual(["clear", "list"]));
  for (const button of [clear, again]) {
    expect(button.getAttribute("aria-disabled")).toBe("true");
    await userEvent.click(button);
  }
  expect(asked).toEqual(["clear", "list"]);
  answer();
  await waitFor(() => expect(screen.queryByText("Ronin")).toBeNull());
});

test("another profile's, refused as not this one's to end, isn't said to be canceled", async () => {
  const ronin = { id: "x4", work: "w4", copy: "c4", title: "Ronin", device: deviceId(), size: "720p", state: "queued" };
  await rowPlays(true, {
    "GET /api/v1/conversions": () => ({
      status: 200,
      body: { downloads: [], others: [{ profile: "kid", profile_name: "Kid", download: ronin }] },
    }),
    "GET /api/v1/devices": () => ({
      status: 200,
      body: { devices: [], may_send: true, may_manage: true, chosen: [] },
    }),
    "DELETE /api/v1/conversions/x4": () => ({
      status: 404,
      body: { code: "not_found", message: "There's nothing here." },
    }),
  });
  await userEvent.click(await screen.findByRole("radio", { name: "Everyone" }));
  await userEvent.click(await screen.findByRole("button", { name: /^Cancel Kid’s Ronin/ }));
  await waitFor(() => expect(said()).toBe("There's nothing here."));
});

test("one removed from this device gives focus to the row beside it", async () => {
  storeKept(keptDownload({ id: "d2", work: "w2", title: "Ronin" }));
  await rowPlays(true, { "DELETE /api/v1/conversions/d1": () => ({ status: 204 }) });
  await userEvent.click(screen.getByRole("button", { name: "Remove Heat from this device" }));
  await waitFor(() => expect(screen.queryByText("Heat")).toBeNull());
  await waitFor(() => expect(document.activeElement?.closest("li")?.textContent).toContain("Ronin"));
});

test("online, the page says other profiles' downloads take room here, and that Remove all is this one's", async () => {
  const estimate = async () => ({ quota: 60e9, usage: 20e9 });
  vi.stubGlobal("navigator", { ...navigator, onLine: true, storage: { estimate } });
  storeKept(
    keptDownload({ id: "d2", work: "w2", title: "Ronin", bytes: 3e9, chunkBytes: 3e9 }),
    keptDownload({ id: "k1", profile: "kid", work: "w3", title: "Up", bytes: 15e9, chunkBytes: 15e9 }),
  );
  await rowPlays(true);
  expect(screen.getByRole("img", { name: /free$/, hidden: true }).getAttribute("aria-label")).toBe(
    "18.0\u00a0GB used by Bosh (yours 3.0\u00a0GB, other profiles 15.0\u00a0GB), 40.0\u00a0GB free",
  );
  expect(screen.getByRole("button", { name: "Remove all of yours from this device" })).toBeTruthy();
});
