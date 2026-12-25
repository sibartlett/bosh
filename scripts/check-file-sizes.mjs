// How long a source file may be (specs/practices.md#the-repository).
//
//   bun scripts/check-file-sizes.mjs     lists the files that are too long, and fails if any
//
// Covered: the Rust, TypeScript, JavaScript and CSS that people write. Not
// SQL migrations, prose or data (JSON, locales, lock files). Generated code
// is in none of these types or is ignored by Git, as web/src/schema.d.ts is.
//
// Lines are counted as `wc -l` does: blank lines, comments and the tests
// inside a Rust file all count.
//
// LISTED names the files that were already too long, with the most lines
// each may have.
import { readFileSync } from "node:fs";
import { fileURLToPath } from "node:url";
import { presentPaths } from "./check-rules.mjs";

export const LISTED = "scripts/long-files.txt";
const CODE = 2000;
const TEST = 3000;

export function covered(path) {
  // The transcoder mirrors Pley's layout. The mockups are drawings, not
  // code that ships.
  if (path.startsWith("crates/transcoder/") || path.startsWith("mockups/")) return false;
  return /\.(?:rs|css|[cm]?[jt]sx?)$/.test(path);
}

export function limit(path) {
  return /(?:^|\/)tests\/|\.test\.[^/]+$/.test(path) ? TEST : CODE;
}

/** The list's lines, each a length and a path, as a map from path to length. */
export function parse(list) {
  const listed = new Map();
  let last = "";
  for (const line of list.split("\n")) {
    if (!line.trim() || line.startsWith("#")) continue;
    const [, lines, path] = line.match(/^(\d+) (\S.*)$/) ?? [];
    if (!path) throw Error(LISTED + ' has a line that isn\'t "<lines> <path>": ' + line);
    if (path <= last) throw Error(LISTED + " names " + path + " twice or out of order. Keep one line each, by path.");
    listed.set(path, Number(lines));
    last = path;
  }
  return listed;
}

/** What's too long, and what in the list is out of date. Only the first is a failure. */
export function checkSizes(sizes, listed) {
  const errors = [];
  const notes = [];
  for (const [path, lines] of sizes) {
    const usual = limit(path);
    const most = Math.max(usual, listed.get(path) ?? 0);
    if (lines <= most) continue;
    const source = most > usual ? ", as " + LISTED + " says." : ".";
    errors.push(path + " has " + lines + " lines. It may have " + most + source);
  }
  for (const [path, most] of listed) {
    const lines = sizes.get(path);
    if (lines === undefined) notes.push(path + " is gone or isn't covered. Remove its line from " + LISTED + ".");
    else if (lines <= limit(path))
      notes.push(path + " is back within " + limit(path) + " lines. Remove its line from " + LISTED + ".");
    else if (lines < most) notes.push(path + " is down to " + lines + " lines. Lower its number in " + LISTED + ".");
  }
  return { errors, notes };
}

const ADVICE = `
First consider moving out a part that does one job, into a file named for that job (never "part 2").
If the file truly has to be this long, set its line in ${LISTED} to its new length and path,
and give the reason under What changed in the pull request.`;

if (import.meta.main) {
  process.chdir(fileURLToPath(new URL("..", import.meta.url)));
  const lines = (path) => readFileSync(path, "utf8").split("\n").length - 1;
  const sizes = new Map(
    presentPaths()
      .filter(covered)
      .map((path) => [path, lines(path)]),
  );
  const { errors, notes } = checkSizes(sizes, parse(readFileSync(LISTED, "utf8")));
  for (const note of notes) console.log(note);
  for (const error of errors) console.error(error);
  if (errors.length) {
    console.error(ADVICE);
    process.exitCode = 1;
  } else console.log("File sizes passed.");
}
