import { afterEach, expect, test } from "vitest";
import { confirming } from "./api";
import { isAsking, pageShown, promptMounted, settleConfirmation } from "./confirm/confirmation";

/** Prompts a test put in the page, taken out after it whatever happened. */
let mounted: (() => void)[] = [];
const prompt = () => mounted.push(promptMounted());

afterEach(() => {
  settleConfirmation(false);
  for (const unmount of mounted) unmount();
  mounted = [];
  pageShown("/");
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
