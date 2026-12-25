import { expect, test } from "bun:test";
import { checkSizes, covered, LISTED, limit, parse } from "./check-file-sizes.mjs";

const check = (sizes, list = "") => checkSizes(new Map(Object.entries(sizes)), parse(list));

test("hand-written source is covered, and not the transcoder, the mockups, migrations, data or prose", () => {
  const yes = ["crates/transcoder-api/src/lib.rs", "web/src/Player.tsx", "web/src/a.css", "demo/main.ts"];
  for (const path of [...yes, "scripts/check.mjs", "web/public/theme.js", "web/vite.config.mts"])
    expect(covered(path)).toBe(true);
  const no = ["crates/transcoder/src/job.rs", "mockups/web/app.js", "crates/db/migrations/1_a.sql"];
  for (const path of [...no, "crates/api/openapi.json", "bun.lock", "README.md", "site/src/index.mdx"])
    expect(covered(path)).toBe(false);
});

test("files under tests/ and *.test.* files may be longer", () => {
  for (const path of ["crates/api/tests/it/play.rs", "tests/a.ts", "web/src/a.test.tsx", "scripts/a.test.mjs"])
    expect(limit(path)).toBe(3000);
  for (const path of ["crates/api/src/lib.rs", "crates/smtp/src/tests.rs", "web/src/latests/a.ts", "web/src/test.ts"])
    expect(limit(path)).toBe(2000);
});

test("a file may reach its limit and no more", () => {
  expect(check({ "a.rs": 2000, "a.test.ts": 3000 })).toEqual({ errors: [], notes: [] });
  expect(check({ "a.rs": 2001, "a.test.ts": 3001 }).errors).toEqual([
    "a.rs has 2001 lines. It may have 2000.",
    "a.test.ts has 3001 lines. It may have 3000.",
  ]);
});

test("a listed file can't grow, and a shorter one passes with a suggestion", () => {
  const list = "# Long files\n\n2500 a.rs\n";
  expect(check({ "a.rs": 2500 }, list)).toEqual({ errors: [], notes: [] });
  expect(check({ "a.rs": 2501 }, list)).toEqual({
    errors: ["a.rs has 2501 lines. It may have 2500, as " + LISTED + " says."],
    notes: [],
  });
  expect(check({ "a.rs": 2400 }, list)).toEqual({
    errors: [],
    notes: ["a.rs is down to 2400 lines. Lower its number in " + LISTED + "."],
  });
});

test("a listed file that's gone or back within its limit passes, and is named", () => {
  expect(check({ "a.rs": 2000 }, "2500 a.rs\n2600 gone.rs")).toEqual({
    errors: [],
    notes: [
      "a.rs is back within 2000 lines. Remove its line from " + LISTED + ".",
      "gone.rs is gone or isn't covered. Remove its line from " + LISTED + ".",
    ],
  });
});

test("a line that can't be read, or a merge that leaves a file twice or out of order, is refused", () => {
  expect(() => parse("a.rs 2500")).toThrow("a.rs 2500");
  expect(() => parse("2,500 a.rs")).toThrow("2,500 a.rs");
  expect(() => parse("<<<<<<< HEAD")).toThrow("<<<<<<< HEAD");
  expect(() => parse("2500 a.rs\n2600 a.rs")).toThrow("a.rs twice");
  expect(() => parse("2500 b.rs\n2600 a.rs")).toThrow("a.rs twice or out of order");
});
