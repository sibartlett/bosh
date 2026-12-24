// What a form says as it goes on to another page (specs/web.md#administration):
// heard there, once, and nothing new is shown for it.
import { screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, onTestFinished, test } from "vitest";
import { act } from "react";
import { closeForms, held, ok, openForms, press, signedIn, type } from "./testing";
import { at, nextFrame, settled, start } from "../testing";

beforeEach(openForms);
afterEach(closeForms);

/** What the page's live region says: only words put in one already there are heard. */
function heard() {
  const said: string[] = [];
  const watch = new MutationObserver((changes) => {
    for (const { target } of changes) {
      const region = (target instanceof Element ? target : target.parentElement)?.closest("[aria-live=polite].sr-only");
      if (region?.textContent) said.push(region.textContent);
    }
  });
  watch.observe(document.body, { childList: true, characterData: true, subtree: true });
  onTestFinished(() => watch.disconnect());
  return said;
}

const smtp = {
  id: "mail",
  integration: "smtp",
  config: { host: "smtp.example.com", from: "library@example.com", port: 587, encryption: "STARTTLS" },
  secrets_set: [],
  health: { state: "online" },
};
const sd = { id: "c-sd", integration: "schedulesdirect", name: "Schedules Direct", config: {}, secrets_set: [] };

test("the mail server replaced is said to be connected, and Back still leads where the person came from", async () => {
  const it = held();
  signedIn({ "PATCH /api/v1/connections/mail": it.route, "GET /api/v1/connections": ok({ items: [smtp] }) });
  const said = heard();
  const { client } = start("/settings/connections/smtp", { state: { notifications: true } });
  await userEvent.click(await screen.findByRole("link", { name: "Replace…" }));
  await type("Username", "user");
  await type("Password", "pass");
  await press("Test and save");
  await it.answer({ status: 200, body: { connection: smtp, facts: [] } });
  await waitFor(() => expect(said).toEqual(["Mail server connected."]));
  await settled(client);
  await nextFrame();
  expect(at.current).toBe("/settings/connections/smtp");
  expect(at.state).toEqual({ notifications: true });
  expect(screen.getAllByText("Mail server connected.")).toHaveLength(1);
  // Not again as the page is gone back to.
  act(() => at.navigate("/settings/users"));
  await screen.findByRole("heading", { level: 1, name: "Users" });
  act(() => at.go(-1));
  await screen.findByRole("button", { name: "Test connection" });
  await settled(client);
  await nextFrame();
  expect(said).toEqual(["Mail server connected."]);
});

test("the mail server added is said to be connected, once", async () => {
  const it = held();
  let items: unknown[] = [];
  signedIn({
    "POST /api/v1/connections": it.route,
    "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
  });
  const said = heard();
  const { client } = start("/settings/connections/smtp");
  await type("SMTP server", "smtp.example.com");
  await type("From address", "library@example.com");
  await type("Username", "user");
  await type("Password", "pass");
  await press("Test and save");
  await it.sent();
  items = [smtp];
  await it.answer({ status: 201, body: { connection: smtp, facts: [] } });
  await waitFor(() => expect(said).toEqual(["Mail server connected."]));
  await settled(client);
  await nextFrame();
  expect(said).toHaveLength(1);
  expect(at.state).toBeNull();
});

test("signed in to Schedules Direct is said on its lineups' page", async () => {
  const it = held();
  let items: unknown[] = [];
  signedIn({
    "POST /api/v1/connections": it.route,
    "GET /api/v1/connections": () => ({ status: 200, body: { items } }),
  });
  const said = heard();
  const { client } = start("/settings/live-tv/guides/sd");
  await type("Schedules Direct user name", "sam.b");
  await type("Password", "secret");
  await press("Sign in");
  await it.sent();
  items = [sd];
  await it.answer({ status: 201, body: { connection: sd, facts: [] } });
  await waitFor(() => expect(said).toEqual(["Signed in to Schedules Direct."]));
  await settled(client);
  await nextFrame();
  expect(at.current).toBe("/settings/live-tv/guides/sd/lineups");
  expect(at.state).toBeNull();
  expect(said).toHaveLength(1);
});
