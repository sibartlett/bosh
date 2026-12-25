// No installed packages needed. CI checks the merged tree against the PR
// base, and only the branch's commits (not GitHub's synthetic merge).
import { changedPaths, screenshotError, siteOnly } from "./pr-screenshots.mjs";
import { checkDocuments } from "./check-doc-links.mjs";
import { execFileSync } from "node:child_process";
import { existsSync, readFileSync } from "node:fs";

export function git(...args) {
  return execFileSync("git", args, { encoding: "utf8", maxBuffer: 32 * 1024 * 1024 });
}

/** Every file here that Git doesn't ignore, committed or not. */
export function presentPaths() {
  // A file in a merge conflict is listed once for each side.
  return [...new Set(git("ls-files", "-z", "--cached", "--others", "--exclude-standard").split("\0"))].filter(
    (file) => file && existsSync(file),
  );
}

const migrations = "crates/db/migrations";
export function migrationErrors(base, files) {
  const errors = [];
  const seen = new Map();
  const version = (file) => file.match(/\/(\d+)_.*\.sql$/)?.[1];
  const latest = base.reduce((max, file) => {
    const n = BigInt(version(file) ?? 0);
    return n > max ? n : max;
  }, 0n);
  for (const file of files) {
    if (!file.endsWith(".sql")) continue;
    const digits = version(file);
    if (!digits) {
      errors.push(file + " needs a numeric version and an underscore");
      continue;
    }
    const n = BigInt(digits);
    if (seen.has(n)) errors.push(file + " shares a migration number with " + seen.get(n));
    seen.set(n, file);
    if (!base.includes(file) && n <= latest) errors.push(file + " must follow " + latest);
  }
  return errors;
}

// Emoji sequences include keycaps and flags. Also reject symbols that
// clients may draw as emoji, including the two symbols in AGENTS.md outside
// Extended_Pictographic. Plain digits and menu separators remain text.
export const emoji = /[\p{Extended_Pictographic}\p{Regional_Indicator}\p{Emoji_Modifier}✓➜\uFE0F\u20E3]/u;
// A single name in instructions may be necessary. A list of alternatives,
// an example or a placeholder should use a general term (DESIGN.md).
const product =
  /\b(?:Kometa|PMM|Infuse|Swiftfin|Findroid|Streamyfin|Authentik|Authelia|Pocket ID|Home Assistant|Cloudflare|cloudflared|Caddy|nginx|Traefik|Pi-hole|1Password|Google Authenticator|Aegis)\b/gi;
export function productExample(key, value) {
  const matches = value.match(product);
  if (!matches) return false;
  return (
    /placeholder/i.test(key) ||
    /\b(?:like|such as|for example|e\.g\.)[, ]+|\bor the like\b/i.test(value) ||
    new Set(matches.map((name) => name.toLowerCase())).size > 1 ||
    value.trim() === matches[0]
  );
}

export function hasTrailer(message) {
  const tool = /^(?:codex|claude(?: code)?|(?:github )?copilot|chatgpt|cursor|gemini)\s*(?:<|$)/i;
  return message.split("\n").some((line) => {
    const text = line.trim();
    if (/^co-authored-by\s*:/i.test(text) || /^(?:[^\w\s]+\s*)?generated (?:with|by)\b/i.test(text)) return true;
    const signer = text.match(/^signed-off-by:\s*(.*)/i)?.[1];
    return signer && (/\[bot\]/i.test(signer) || tool.test(signer));
  });
}

function checkFile(file, errors) {
  const source = readFileSync(file, "utf8");
  const catalog = file.startsWith("web/src/locales/en/") || file === "crates/i18n/locales/en.json";
  if (catalog && file.endsWith(".json")) {
    function visit(key, value) {
      if (typeof value === "string") {
        if (productExample(key, value)) errors.push(file + " " + key + " uses a product example. Use a general term.");
        if (file.startsWith("web/") && emoji.test(value))
          errors.push(file + " " + key + " contains emoji. Use an icon.");
      } else if (value && typeof value === "object") {
        for (const [name, child] of Object.entries(value)) visit(key ? key + "." + name : name, child);
      }
    }
    visit("", JSON.parse(source));
  } else {
    source.split("\n").forEach((line, i) => {
      if (emoji.test(line)) errors.push(file + ":" + (i + 1) + " contains emoji. Use an icon.");
    });
  }
}

// Cargo doesn't build a library's own tests under `test = false`, so one
// written there would never run, and say nothing (specs/practices.md#testing).
export function unbuiltTestErrors(paths, read = (file) => readFileSync(file, "utf8")) {
  const untested = paths
    .filter((file) => /^crates\/[^/]+\/Cargo\.toml$/.test(file))
    .filter((file) => /^\[lib\]\n(?:(?!\[).*\n)*?test\s*=\s*false\b/m.test(read(file)))
    .map((file) => file.replace("Cargo.toml", "src/"));
  return paths
    .filter((file) => file.endsWith(".rs") && untested.some((folder) => file.startsWith(folder)))
    .filter((file) => /^\s*#\[(?:test\]|tokio::test\b|cfg\(test\)\])/m.test(read(file)))
    .map((file) => file + " has tests that never run. Move them to the crate's tests/it.");
}

export function checkRules(pr) {
  const errors = [];
  // Main may have gained a newer migration since this branch forked.
  const base = pr?.base.sha ?? "origin/main";
  const head = pr?.head.sha ?? "HEAD";
  const paths = presentPaths();
  const checked = [
    migrations,
    "web/src",
    "web/public",
    "web/index.html",
    "web/worker",
    "site/src",
    "site/public",
    "crates/i18n/locales/en.json",
  ];
  const files = paths.filter((file) => checked.some((path) => file === path || file.startsWith(path + "/")));
  errors.push(...checkDocuments(paths));
  errors.push(...unbuiltTestErrors(paths));
  errors.push(
    ...migrationErrors(
      git("ls-tree", "-r", "--name-only", "-z", base, "--", migrations).split("\0"),
      files.filter((f) => f.startsWith(migrations + "/")),
    ),
  );
  for (const file of files) {
    if (/\.(?:[cm]?[jt]sx?|astro|css|html|json|mdx?|svg|txt|webmanifest)$/.test(file)) checkFile(file, errors);
  }
  const commits = git("log", "-z", "--format=%h %B", base + ".." + head).split("\0");
  for (const commit of commits) {
    const space = commit.indexOf(" ");
    if (hasTrailer(commit.slice(space + 1)))
      errors.push("Remove attribution trailers from commit " + commit.slice(0, space));
  }
  const missing = screenshotError(pr, siteOnly(changedPaths(base, head)));
  if (missing) errors.push(missing);
  if (hasTrailer(pr?.body ?? "")) errors.push("Remove attribution trailers from the pull request description.");
  return errors;
}

// The event has the pull request as it was. Its labels, description and state may have changed since,
// and a run started again gets the same event. The commits stay the ones checked out.
export function asItIsNow(pr, get = (path) => execFileSync("gh", ["api", path], { encoding: "utf8" }), wait = 2000) {
  if (!pr) return;
  for (let tries = 1; ; tries++) {
    try {
      const now = JSON.parse(get("repos/" + pr.base.repo.full_name + "/pulls/" + pr.number));
      const { body, labels, draft, state } = now;
      return { ...pr, body, labels, draft, state };
    } catch (err) {
      if (tries === 4) throw err;
      Bun.sleepSync(wait * tries);
    }
  }
}

if (import.meta.main) {
  const event = process.env.GITHUB_EVENT_PATH;
  const pr = asItIsNow(event ? JSON.parse(readFileSync(event, "utf8")).pull_request : undefined);
  // The branch of one merged or closed may be gone.
  const errors = pr?.state === "closed" ? [] : checkRules(pr);
  for (const error of errors) console.error(error);
  if (errors.length) process.exitCode = 1;
  else console.log("Repository rules passed.");
}
