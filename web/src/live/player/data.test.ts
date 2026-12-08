import { expect, test } from "vitest";
import { t } from "../../i18n";
import { minutesLeft, progressAt, timeSpan } from "./data";

test("a program's times are times alone, across midnight too", () => {
  const at = (h: number, m = 0, day = 27) => new Date(2026, 10, day, h, m).getTime();
  expect(timeSpan(at(20), at(21))).not.toMatch(/2026/);
  expect(timeSpan(at(22), at(0, 30, 28))).toBe(
    `${new Date(at(22)).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" })} – ${new Date(at(0, 30, 28)).toLocaleTimeString("en-US", { hour: "numeric", minute: "2-digit" })}`,
  );
});

test("a program's progress stays from 0 to 1, and its last minute is still a minute left", () => {
  const program = { start: 60_000, stop: 3_660_000 };
  expect(progressAt(program, 0)).toBe(0);
  expect(progressAt(program, 1_860_000)).toBe(0.5);
  expect(progressAt(program, 4_000_000)).toBe(1);
  expect(progressAt({ start: 5, stop: 5 }, 5)).toBe(0);
  expect(minutesLeft(program, 1_860_000)).toBe(30);
  expect(minutesLeft(program, 3_650_000)).toBe(1);
});

test("the cast remote says one minute left, and many minutes", () => {
  const said = (count: number) => t("live:cast.endsAt", { title: "News", time: "9:00 PM", count });
  expect(said(1)).toBe("News ends at 9:00 PM, 1 minute left.");
  expect(said(2)).toBe("News ends at 9:00 PM, 2 minutes left.");
});
