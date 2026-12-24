import { afterEach, expect, test, vi } from "vitest";
import { api, confirming } from "./api";
import { forgetTakenUp, isDropped, takeUp } from "./askedAs";
import { endAsking, isAsking, pageShown, promptMounted, settleConfirmation } from "./confirm/confirmation";

/** Prompts a test put in the page, taken out after it whatever happened. */
let mounted: (() => void)[] = [];
const prompt = () => mounted.push(promptMounted());

afterEach(() => {
  settleConfirmation(false);
  for (const unmount of mounted) unmount();
  mounted = [];
  pageShown("/");
  forgetTakenUp();
  vi.unstubAllGlobals();
});

const refused = () =>
  new Response(JSON.stringify({ code: "confirmation_required", message: "Confirm it's you." }), { status: 403 });
const fine = () => new Response("{}", { status: 200 });

test("a request that needn't confirm is sent once (#185)", async () => {
  let sends = 0;
  const response = await confirming(async () => (sends++, fine()));
  expect(response.status).toBe(200);
  expect(sends).toBe(1);
});

test("a refusal, confirmed while it was on its way, is made again by its sender, once", async () => {
  let sends = 0;
  const response = await confirming(async () => {
    sends++;
    if (sends === 1) {
      settleConfirmation(true);
      return refused();
    }
    return refused();
  });
  // Made again by `send` (an upload reads its file again), and a second refusal is the answer.
  expect(sends).toBe(2);
  expect(response.status).toBe(403);
});

test("with nothing in the page to ask, the refusal is the answer", async () => {
  let sends = 0;
  const response = await confirming(async () => (sends++, refused()));
  expect(sends).toBe(1);
  expect(response.status).toBe(403);
});

test("a read a page makes by itself, away from administration, is refused without asking", async () => {
  prompt();
  pageShown("/live");
  let sends = 0;
  const response = await confirming(async () => (sends++, refused()), "read");
  expect(response.status).toBe(403);
  expect(sends).toBe(1);
  expect(isAsking()).toBe(false);
});

test("a read on an administration page asks, and a read elsewhere waits on that asking", async () => {
  prompt();
  pageShown("/settings/users");
  let sends = 0;
  const send = async () => (++sends > 2 ? fine() : refused());
  const asked = confirming(send, "read");
  await expect.poll(isAsking).toBe(true);
  pageShown("/live");
  const waiting = confirming(send, "read");
  await expect.poll(() => sends).toBe(2);
  settleConfirmation(true);
  expect((await asked).status).toBe(200);
  expect((await waiting).status).toBe(200);
});

test("a change asks wherever it's made", async () => {
  prompt();
  pageShown("/libraries/l1");
  const asked = confirming(async () => refused());
  await expect.poll(isAsking).toBe(true);
  settleConfirmation(false);
  expect((await asked).status).toBe(403);
});

test("a read sent from Settings, refused once the person has gone, doesn't ask", async () => {
  prompt();
  pageShown("/settings/server");
  let answer!: (response: Response) => void;
  const asked = confirming(() => new Promise<Response>((resolve) => (answer = resolve)), "read");
  pageShown("/");
  answer(refused());
  expect((await asked).status).toBe(403);
  expect(isAsking()).toBe(false);
});

test("cancelled, a page's own reads don't ask again until the person does something or leaves", async () => {
  prompt();
  pageShown("/settings/network");
  const read = () => confirming(async () => refused(), "read");
  const first = read();
  await expect.poll(isAsking).toBe(true);
  settleConfirmation(false);
  expect((await first).status).toBe(403);
  // The page asks the server again by itself.
  expect((await read()).status).toBe(403);
  expect(isAsking()).toBe(false);

  // A change still asks.
  const change = confirming(async () => refused());
  await expect.poll(isAsking).toBe(true);
  settleConfirmation(false);
  await change;

  // Try again, a filter changed, Show more: what's read for it asks.
  const button = document.body.appendChild(document.createElement("button"));
  const field = document.body.appendChild(document.createElement("textarea"));
  // Typing, or a press beside the controls, reads nothing.
  for (const type of ["keydown", "input", "click"]) field.dispatchEvent(new Event(type, { bubbles: true }));
  document.body.dispatchEvent(new Event("click", { bubbles: true }));
  expect((await read()).status).toBe(403);
  expect(isAsking()).toBe(false);
  // Pressed while the page's own read was on its way: it's the one that answers.
  const joined = confirming(
    async () => (button.dispatchEvent(new Event("click", { bubbles: true })), refused()),
    "read",
  );
  await expect.poll(isAsking).toBe(true);
  settleConfirmation(false);
  await joined;
  button.click();
  button.remove();
  field.remove();
  const again = read();
  await expect.poll(isAsking).toBe(true);
  settleConfirmation(false);
  await again;
  expect((await read()).status).toBe(403);
  expect(isAsking()).toBe(false);

  pageShown("/settings/users");
  const elsewhere = read();
  await expect.poll(isAsking).toBe(true);
  settleConfirmation(false);
  await elsewhere;
});

test("a background read never asks, and waits on an asking already open", async () => {
  prompt();
  pageShown("/settings/network");
  expect((await confirming(async () => refused(), "background")).status).toBe(403);
  expect(isAsking()).toBe(false);

  let sends = 0;
  const asked = confirming(async () => refused());
  await expect.poll(isAsking).toBe(true);
  const waiting = confirming(async () => (++sends > 1 ? fine() : refused()), "background");
  await expect.poll(() => sends).toBe(1);
  settleConfirmation(true);
  await asked;
  expect((await waiting).status).toBe(200);
});

test.each([
  [
    "single sign-on's start, which names no profile",
    () => api.POST("/api/v1/auth/sso/start", { body: {} as never }),
    false,
  ],
  ["a change", () => api.PATCH("/api/v1/network/settings", { body: {} }), true],
])("%s, waiting on the password as another tab switches profile, isn't sent again", async (_, ask, said) => {
  prompt();
  pageShown("/settings/network");
  takeUp("p");
  let sends = 0;
  vi.stubGlobal("fetch", async () => (sends++, refused()));
  const answered = ask();
  await vi.waitFor(() => expect(isAsking()).toBe(true));
  takeUp("kid", true);
  endAsking();
  expect((await answered).response.ok).toBe(false);
  expect(sends).toBe(1);
  expect(isAsking()).toBe(false);
  expect(isDropped()).toBe(said);
});
