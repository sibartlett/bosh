// Settings pages opened at one of their sections (`/settings/server#quiet-hours`):
// brought into view as they're opened, but not past what the top of the page
// says once a switch of profile has it drawn afresh.
import { act, cleanup, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetTakenUp, noteDropped } from "../askedAs";
import { focused, held, ok, signedIn } from "../forms/testing";
import { forgetShellShown } from "../shell/Shell";
import { policies } from "./NotifierArea";
import { isRestoring } from "../shell/scrollPlace";
import { backgroundQuery } from "../activity/background";
import { nowWatching } from "../signin/session";
import { alex, at, DROPPED, nextFrame, settled, start } from "../testing";

await pages.settings();

/** What was brought into view, by its id. */
const shown = vi.fn<(id: string) => void>();
beforeEach(() => {
  vi.stubGlobal("scrollTo", vi.fn());
  shown.mockClear();
  Element.prototype.scrollIntoView = function (this: Element) {
    shown(this.id);
  };
  onTestFinished(() => void Reflect.deleteProperty(Element.prototype, "scrollIntoView"));
});
afterEach(() => {
  cleanup();
  forgetTakenUp();
  vi.unstubAllGlobals();
  forgetShellShown();
});

const hours = { learned: true, from: 2, to: 6, zone: "Europe/London", now: false };
const routes = {
  "GET /api/v1/libraries/background": ok({ quiet_hours: hours, kinds: [] }),
  "GET /api/v1/server/history": ok({ keep: "1y" }),
  "GET /api/v1/server/notifications": ok([
    { service: "email", configured: true, connected: true, paused: false, failed: false, audience: "admins" },
  ]),
};

/** Another tab switches to Alex, a change dropped with it. */
const switched = async (client: ReturnType<typeof start>["client"]) => {
  await act(async () => {
    nowWatching(client, alex as never, true);
    noteDropped();
  });
  expect(await screen.findByText(DROPPED)).toBeTruthy();
  await settled(client);
  await nextFrame();
  await nextFrame();
};

test.each([
  ["quiet-hours", "Quiet hours"],
  ["server-history", "History"],
])("Server opened at #%s goes there, but not past what a switch of profile dropped", async (id, name) => {
  signedIn(routes);
  const { client } = start(`/settings/server#${id}`);
  await screen.findByRole("region", { name });
  await waitFor(() => expect(shown).toHaveBeenCalledWith(id));
  await settled(client);
  shown.mockClear();
  await switched(client);
  expect(screen.getByRole("region", { name })).toBeTruthy();
  expect(shown).not.toHaveBeenCalled();
});

test("Notifications opened at #email has it focused, but not past what a switch of profile dropped", async () => {
  signedIn(routes);
  const { client } = start("/settings/notifications#email");
  const who = await screen.findByRole("combobox");
  await waitFor(() => expect(focused()).toBe(who));
  await switched(client);
  expect(screen.getByRole("combobox")).toBeTruthy();
  expect(focused()).not.toBe(screen.getByRole("combobox"));
});

test("Back to Notifications opened at #email gives focus to what they left it by", async () => {
  signedIn({ ...routes, "GET /api/v1/connections": ok([]) });
  const { client } = start("/settings/notifications#email");
  const who = await screen.findByRole("combobox");
  await waitFor(() => expect(focused()).toBe(who));
  await userEvent.click(document.querySelector("main a[href='/settings/connections/smtp']")!);
  await waitFor(() => expect(at.current).toBe("/settings/connections/smtp"));
  await settled(client);
  await act(async () => void at.go(-1));
  await screen.findByRole("combobox");
  await waitFor(() => expect(focused()?.getAttribute("href")).toBe("/settings/connections/smtp"));
  await nextFrame();
  expect(focused()?.getAttribute("href")).toBe("/settings/connections/smtp");
});

test("Back to Server opened at #quiet-hours stays where they left it, though the section's read late", async () => {
  const it = held();
  let late = false;
  signedIn({
    ...routes,
    "GET /api/v1/libraries/background": async (body, url) =>
      late ? it.route(body, url) : { status: 200, body: { quiet_hours: hours, kinds: [] } },
  });
  const { client } = start("/settings/server#quiet-hours");
  await waitFor(() => expect(shown).toHaveBeenCalledWith("quiet-hours"));
  await userEvent.click(document.querySelector("a[href='/settings/users']")!);
  await waitFor(() => expect(at.current).toBe("/settings/users"));
  await settled(client);
  client.removeQueries({ queryKey: backgroundQuery.queryKey });
  late = true;
  shown.mockClear();
  act(() => at.go(-1));
  await it.sent();
  await waitFor(() => expect(isRestoring()).toBe(false));
  await it.answer({ status: 200, body: { quiet_hours: hours, kinds: [] } });
  await screen.findByRole("region", { name: "Quiet hours" });
  await nextFrame();
  await nextFrame();
  expect(shown).not.toHaveBeenCalled();
});

test("Back to Notifications opened at #email stays where they left it, though it's read late", async () => {
  const it = held();
  const read = routes["GET /api/v1/server/notifications"];
  let late = false;
  signedIn({
    ...routes,
    "GET /api/v1/server/notifications": async (body, url) => (late ? it.route(body, url) : read(body, url)),
  });
  const { client } = start("/settings/notifications#email");
  const who = await screen.findByRole("combobox");
  await waitFor(() => expect(focused()).toBe(who));
  await userEvent.click(document.querySelector("a[href='/settings/users']")!);
  await waitFor(() => expect(at.current).toBe("/settings/users"));
  await settled(client);
  client.removeQueries({ queryKey: policies.queryKey });
  late = true;
  act(() => at.go(-1));
  await it.sent();
  await waitFor(() => expect(isRestoring()).toBe(false));
  await it.answer(read(undefined, undefined as never) as never);
  const again = await screen.findByRole("combobox");
  await nextFrame();
  await nextFrame();
  expect(focused()).not.toBe(again);
});
