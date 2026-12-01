import { expect, test } from "vitest";
import { confirming } from "./api";
import { settleConfirmation } from "./confirm/confirmation";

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
