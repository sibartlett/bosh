import { cleanup, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { afterEach, beforeEach, expect, test, vi } from "vitest";
import { pages } from "../ahead";
import { forgetShellShown } from "../shell/Shell";
import { me, serve, start } from "../testing";

// The page's code, loaded on demand, is read before the first test, whose waits it would use up on a busy computer.
await pages.settings();

const PATCH = "PATCH /api/v1/playback/settings";
const never = {
  transcoder: null,
  video_conversions: { value: 4, set: null, default: 4, at_most: 32 },
  streams: { value: 8, set: null, default: 8, at_most: 64 },
  convert_video: true,
  picture_subtitles: "burn",
  conversions_budget_gb: 50,
  conversions_budget_at_most_gb: 100_000,
  low_disk_gb: 5,
  low_disk_at_most_gb: 1000,
  low_disk_percent: 5,
  low_disk_at_most_percent: 50,
};

/** Settings → Playback's Low disk space, as `view` has it, `refuse` answering a change when it says why. */
async function section(refuse?: (body: object) => object | null, held?: () => Promise<void>) {
  let view = never;
  const sent = serve({
    "GET /api/v1/auth/setup": () => ({ status: 200, body: { needed: false } }),
    "GET /api/v1/me": () => ({ status: 200, body: me }),
    "GET /api/v1/libraries": () => ({ status: 200, body: { items: [] } }),
    "GET /api/v1/playback/settings": () => ({ status: 200, body: view }),
    [PATCH]: async (body) => {
      await held?.();
      const no = refuse?.(body as object);
      if (no) return { status: 422, body: no };
      const change = body as { low_disk_gb?: number | null; low_disk_percent?: number | null };
      const or = (to: number | null | undefined, was: number) => (to === undefined ? was : (to ?? 5));
      view = {
        ...view,
        low_disk_gb: or(change.low_disk_gb, view.low_disk_gb),
        low_disk_percent: or(change.low_disk_percent, view.low_disk_percent),
      };
      return { status: 200, body: view };
    },
  });
  start("/settings/playback");
  const heading = await screen.findByRole("heading", { name: /^Low disk space/ });
  return {
    changes: () => sent.filter((s) => s.route === PATCH).map((s) => s.body),
    of: within(heading.closest("section")!),
  };
}

beforeEach(() => void vi.stubGlobal("scrollTo", vi.fn()));
afterEach(() => {
  cleanup();
  vi.unstubAllGlobals();
  forgetShellShown();
});

test("each is saved as it's left, and both go back to the defaults", async () => {
  const { of, changes } = await section();
  const user = userEvent.setup();
  const [space, share] = [of.getByLabelText("Free space, in GB"), of.getByLabelText("Share of the disk, in %")];
  expect(of.queryByRole("button")).toBeNull();
  await user.clear(space);
  await user.type(space, "20");
  await user.tab();
  await waitFor(() => expect(changes()).toEqual([{ low_disk_gb: 20 }]));
  await user.clear(share);
  await user.type(share, "10{Enter}");
  await waitFor(() => expect(changes()).toEqual([{ low_disk_gb: 20 }, { low_disk_percent: 10 }]));
  await user.click(await of.findByRole("button", { name: "Use the defaults, 5 GB and 5%" }));
  await waitFor(() => expect(changes()).toHaveLength(3));
  expect(changes()[2]).toEqual({ low_disk_gb: null, low_disk_percent: null });
  await waitFor(() => expect((of.getByLabelText("Free space, in GB") as HTMLInputElement).value).toBe("5"));
  // The button's gone: what it changed has focus.
  await waitFor(() => expect(of.queryByRole("button")).toBeNull());
  expect(document.activeElement).toBe(of.getByLabelText("Free space, in GB"));
});

test("a number changed back while the first is being saved is saved again", async () => {
  let answer = () => {};
  const held = new Promise<void>((done) => (answer = done));
  const { of, changes } = await section(undefined, () => held);
  const user = userEvent.setup();
  const space = of.getByLabelText("Free space, in GB") as HTMLInputElement;
  for (const text of ["20", "5"]) {
    await user.clear(space);
    await user.type(space, `${text}{Enter}`);
  }
  answer();
  await waitFor(() => expect(changes()).toEqual([{ low_disk_gb: 20 }, { low_disk_gb: 5 }]));
  await waitFor(() => expect(space.value).toBe("5"));
});

test("a number changed twice while the first is being saved ends as it was last left", async () => {
  // Each answered by itself.
  const answers: (() => void)[] = [];
  const { of, changes } = await section(undefined, () => new Promise<void>((done) => answers.push(done)));
  const user = userEvent.setup();
  const space = of.getByLabelText("Free space, in GB") as HTMLInputElement;
  const type = async (text: string) => {
    await user.clear(space);
    await user.type(space, `${text}{Enter}`);
  };
  await type("20");
  await type("5");
  await waitFor(() => expect(answers).toHaveLength(1));
  answers[0]!();
  // 20 is saved, and 5 on its way.
  await waitFor(() => expect(answers).toHaveLength(2));
  await of.findByRole("button", { name: /^Use the defaults/ });
  await type("20");
  // Written again as it's sent: the answer for 5 doesn't show in it, nor is saved by leaving it.
  await user.type(space, "{Backspace}0");
  answers[1]!();
  await waitFor(() => expect(answers).toHaveLength(3));
  expect(space.value).toBe("20");
  await user.tab();
  answers[2]!();
  await waitFor(() => expect(of.queryByRole("button", { name: /^Use the defaults/ })).toBeTruthy());
  expect(changes()).toEqual([{ low_disk_gb: 20 }, { low_disk_gb: 5 }, { low_disk_gb: 20 }]);
  expect(space.value).toBe("20");
});

test("anything out of bounds is refused where it's typed, and never sent; the defaults clear it", async () => {
  const { of, changes } = await section();
  const user = userEvent.setup();
  const type = async (label: string, text: string) => {
    const field = of.getByLabelText(label);
    await user.clear(field);
    if (text) await user.type(field, text);
    await user.tab();
  };
  for (const text of ["0", "1001", "2.5", "", "much"]) {
    await type("Free space, in GB", text);
    expect(of.getByText("Enter from 1 to 1,000 GB."), text).toBeTruthy();
  }
  for (const text of ["0", "51"]) {
    await type("Share of the disk, in %", text);
    expect(of.getByText("Enter from 1 to 50%."), text).toBeTruthy();
  }
  expect(changes()).toEqual([]);
  // One saved, the other still wrong: the defaults put both right.
  await type("Free space, in GB", "8");
  await user.click(await of.findByRole("button", { name: /^Use the defaults/ }));
  await waitFor(() => expect((of.getByLabelText("Share of the disk, in %") as HTMLInputElement).value).toBe("5"));
  expect(of.queryByText(/^Enter from/)).toBeNull();
});

test("what the server refuses is said under the field it's about", async () => {
  const { of } = await section(() => ({
    code: "invalid",
    message: "Check the fields.",
    details: { fields: { low_disk_percent: "The share of a disk to warn at is 1 to 50%." } },
  }));
  const user = userEvent.setup();
  const share = of.getByLabelText("Share of the disk, in %");
  await user.clear(share);
  await user.type(share, "9{Enter}");
  expect(await of.findByText("The share of a disk to warn at is 1 to 50%.")).toBeTruthy();
  expect(share.getAttribute("aria-invalid")).toBe("true");
});
