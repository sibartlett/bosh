import { expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync, mkdirSync, renameSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { groups, changedPaths, runChecks } from "./check.mjs";
import { checkRules, git, emoji, hasTrailer, migrationErrors, productExample } from "./check-rules.mjs";

test("path groups include shared inputs and API changes", () => {
  expect(groups(["AGENTS.md"])).toEqual({ server: false, web: false, site: false });
  expect(groups(["crates/api/src/lib.rs"])).toEqual({ server: true, web: true, site: false });
  expect(groups([".sqlx/query.json", "demo/main.ts", "site/src/index.astro"])).toEqual({
    server: true,
    web: true,
    site: true,
  });
  expect(groups(["web/src/a.tsx"])).toEqual({ server: false, web: true, site: false });
  expect(groups([".github/workflows/server.yml"]).server).toBe(true);
});

test("one failure does not prevent independent checks, including doc tests", () => {
  const calls = [];
  const results = runChecks({ server: true, web: true, site: true }, (cmd, cwd, env) => {
    calls.push([cmd, cwd, env]);
    return !cmd.includes("nextest") && !cmd.includes("migrate");
  });
  expect(results.filter(([s]) => s === "FAIL")).toHaveLength(2);
  expect(calls).toContainEqual(["cargo test --workspace --doc --no-fail-fast", ".", { SQLX_OFFLINE: "true" }]);
  expect(calls.at(-1)).toEqual(["bun run check:docs", "site", {}]);
  expect(calls.some(([cmd]) => cmd.includes("prepare"))).toBe(false);
  expect(calls.some(([cmd]) => cmd === "cargo deny check")).toBe(true);
});

test("migration order and uniqueness compare numbers, including leading zeros", () => {
  const base = ["db/9_old.sql"];
  expect(migrationErrors(base, [...base, "db/10_next.sql"])).toEqual([]);
  expect(migrationErrors(base, ["db/8_old.sql", "db/10_first.sql", "db/010_second.sql", "db/bad.sql"])).toHaveLength(3);
});

test("symbols, flags, keycaps and emoji are caught without banning ordinary text", () => {
  for (const value of ["✓", "➜", "↗", "🚀", "🇨🇦", "1️⃣", "👩‍💻"]) expect(emoji.test(value)).toBe(true);
  expect(emoji.test("Settings → Users #1 * 100%")).toBe(false);
});

test("product examples and placeholders are distinct from names and instructions", () => {
  expect(productExample("line", "Apps like Infuse")).toBe(true);
  expect(productExample("namePlaceholder", "Home Assistant")).toBe(true);
  expect(productExample("line", "Caddy, nginx or Traefik, your own domain and a port forward")).toBe(true);
  expect(productExample("line", "Connect Radarr")).toBe(false);
  expect(productExample("line", "Use Cloudflare to update your Cloudflare account.")).toBe(false);
  expect(productExample("line", "Swiftfin · iPad")).toBe(false);
  expect(productExample("line", "Sign in with {{name}}")).toBe(false);
});

test("attribution lines, including bots, are rejected without flagging ordinary prose", () => {
  for (const value of ["Co-Authored-By: a", "Generated with a tool", "Signed-off-by: tool[bot]"])
    expect(hasTrailer("body\n\n" + value)).toBe(true);
  expect(hasTrailer("Signed-off-by: Claude Martin <person@example.invalid>")).toBe(false);
  expect(hasTrailer("Signed-off-by: Claude Code <tool@example.invalid>")).toBe(true);
  expect(hasTrailer("Remove Co-Authored-By trailers\nSigned-off-by: A Person")).toBe(false);
});

test("the branch, index, tracked edits, deleted and untracked files are all covered", () => {
  const cwd = process.cwd();
  // A hook can export GIT_DIR and GIT_INDEX_FILE. Never run fixture
  // commits or checkouts against the caller's repository.
  const inherited = git("rev-parse", "--local-env-vars")
    .trim()
    .split("\n")
    .filter((key) => key in process.env);
  const saved = Object.fromEntries(inherited.map((key) => [key, process.env[key]]));
  const dir = mkdtempSync(join(tmpdir(), "bosh-rules-"));
  try {
    for (const key of inherited) delete process.env[key];
    process.chdir(dir);
    git("init", "-q");
    git("config", "core.hooksPath", join(dir, "no-hooks"));
    const commit = (message) =>
      git(
        "-c",
        "user.name=Test",
        "-c",
        "user.email=test@example.invalid",
        "-c",
        "commit.gpgSign=false",
        "commit",
        "-qm",
        message,
      );
    mkdirSync("web/src", { recursive: true });
    writeFileSync("web/src/old.ts", "old");
    writeFileSync("note", "first");
    writeFileSync("web/src/index.ts", "original");
    git("add", ".");
    commit("base");
    git("update-ref", "refs/remotes/origin/main", "HEAD");
    const base = git("rev-parse", "HEAD").trim();
    mkdirSync("crates/db/migrations", { recursive: true });
    writeFileSync("crates/db/migrations/20_new.sql", "");
    git("add", "-A");
    commit("migration on main");
    git("update-ref", "refs/remotes/origin/main", "HEAD");
    git("checkout", "-q", "--detach", base);
    mkdirSync("crates/db/migrations", { recursive: true });
    writeFileSync("crates/db/migrations/19_branch.sql", "");
    expect(checkRules()).toEqual(["crates/db/migrations/19_branch.sql must follow 20"]);
    rmSync("crates/db/migrations/19_branch.sql");
    renameSync("web/src/old.ts", "moved");
    git("add", "-A");
    commit("change\n\nGenerated with a tool");
    writeFileSync("note", "changed");
    writeFileSync("staged", "new");
    writeFileSync("web/src/index.ts", "staged");
    git("add", "staged", "web/src/index.ts");
    writeFileSync("web/src/index.ts", "original");
    writeFileSync("web/src/a b.ts", "🚀");
    expect(changedPaths().sort()).toEqual([
      "moved",
      "note",
      "staged",
      "web/src/a b.ts",
      "web/src/index.ts",
      "web/src/old.ts",
    ]);
    expect(checkRules()).toHaveLength(2);
    mkdirSync("site/src", { recursive: true });
    writeFileSync("site/src/home.astro", "<h1>Welcome ✓</h1>");
    mkdirSync("web/src/locales/en", { recursive: true });
    writeFileSync("web/src/locales/en/apps.json", JSON.stringify({ apps: { line: "Apps like Swiftfin" } }));
    expect(checkRules({ base: { sha: base }, head: { sha: base }, body: "Co-authored-by: robot" })).toEqual([
      "site/src/home.astro:1 contains emoji. Use an icon.",
      "web/src/a b.ts:1 contains emoji. Use an icon.",
      "web/src/locales/en/apps.json apps.line uses a product example. Use a general term.",
      "Remove attribution trailers from the pull request description.",
    ]);
  } finally {
    Object.assign(process.env, saved);
    process.chdir(cwd);
    rmSync(dir, { recursive: true, force: true });
  }
});
