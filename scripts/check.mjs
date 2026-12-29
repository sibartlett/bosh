// Run from the root with bun scripts/check.mjs [--all]. Each check gets its own result.
import { spawnSync } from "node:child_process";
import { mkdtempSync, readFileSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { git } from "./check-rules.mjs";

export function changedPaths() {
  const base = git("merge-base", "origin/main", "HEAD").trim();
  // A working edit can undo a staged change. Count both sides of the index.
  const diff = (...args) => git("diff", "--no-renames", "--name-only", "-z", ...args, "--").split("\0");
  return [
    ...new Set(
      [
        ...diff(base, "HEAD"),
        ...diff("--cached"),
        ...diff(),
        ...git("ls-files", "-zo", "--exclude-standard").split("\0"),
      ].filter(Boolean),
    ),
  ];
}

// These workflows use the same positive path globs for pushes and pull requests.
function matchesWorkflow(file, paths) {
  const url = new URL("../.github/workflows/" + file, import.meta.url);
  const { on } = Bun.YAML.parse(readFileSync(url, "utf8"));
  return on.pull_request.paths.some((pattern) => {
    const glob = new Bun.Glob(pattern);
    return paths.some((path) => glob.match(path));
  });
}

export function groups(paths) {
  const web =
    /^(web\/|demo\/|crates\/api\/|crates\/i18n\/(locales\/en|tests\/possessives)\.json$|crates\/live\/src\/countries\.txt$|package\.json$|bun\.lock$|\.prettier(rc\.json5|ignore)$|\.github\/workflows\/web\.yml$)/;
  return {
    server:
      matchesWorkflow("server.yml", paths) ||
      paths.some((p) => p.startsWith(".cargo/") || (p.endsWith(".rs") && !p.startsWith("tools/"))),
    bench: matchesWorkflow("iroh-bench.yml", paths),
    jellyfin: matchesWorkflow("jellyfin-tests.yml", paths),
    web: paths.some((p) => web.test(p) || p.endsWith("/openapi.json") || p === "openapi.json"),
    site: paths.some((p) => p.startsWith("site/") || p === ".github/workflows/web.yml"),
  };
}

export function runChecks(selected, run) {
  const results = [];
  function check(command, cwd = ".", env = {}) {
    const label = cwd === "." ? command : cwd + "/ " + command;
    const ok = run(command, cwd, env);
    results.push([ok ? "PASS" : "FAIL", label]);
    return ok;
  }
  const skip = (area) => results.push(["SKIP", area + " (no relevant paths changed)"]);
  check("bun run format:check");
  check("bun scripts/check-spelling.mjs");
  check("bun test ./scripts");
  check("bun scripts/check-rules.mjs");
  check("bun scripts/check-file-sizes.mjs");
  if (selected.jellyfin) check("python3 -m unittest discover -s tools/jellyfin");
  else skip("Jellyfin comparison tests");
  const offline = { SQLX_OFFLINE: "true" };
  const rust = selected.server || selected.bench;
  if (rust) check("cargo fmt --all --check");
  // A workspace build can enable dependency features the tool alone doesn't have.
  if (selected.bench) check("cargo clippy -p iroh-bench --all-targets --locked -- -D warnings", ".", offline);
  if (selected.server) {
    check("cargo clippy --workspace --all-targets --all-features -- -D warnings", ".", offline);
    // Without the crates' `test-util` features, which hide code that only tests still use.
    check("cargo clippy -p bosh -- -D warnings", ".", offline);
    // Only migrate our own throwaway database, even with DATABASE_URL set.
    const temp = mkdtempSync(join(tmpdir(), "bosh-check-"));
    try {
      check("cargo nextest run --workspace --test-threads 4", ".", { ...offline, BOSH_TEST_DB_DIR: temp });
      check("cargo test --workspace --doc --no-fail-fast", ".", offline);
      const db = { DATABASE_URL: "sqlite:" + join(temp, "check.db"), SQLX_OFFLINE: "false" };
      if (
        check("cargo sqlx database create", ".", db) &&
        check("cargo sqlx migrate run --source crates/db/migrations", ".", db)
      ) {
        check("cargo sqlx prepare --workspace --check", ".", db);
      } else results.push(["SKIP", "SQLx prepare (database setup failed)"]);
    } finally {
      rmSync(temp, { recursive: true, force: true });
    }
  }
  if (rust) {
    check("cargo deny check");
    check("node scripts/check-boundaries.mjs");
  } else skip("Rust");
  if (selected.web) {
    check("bun run check", "web");
    if (check("bun run build", "web")) {
      check("bun run check:size", "web");
      check("bun run check:size:bun", "web");
    } else results.push(["SKIP", "Client size (client build failed)"]);
    check("bun run check", "demo");
    check("bun test", "demo");
  } else skip("Web and demo");
  if (selected.site) {
    check("bun run build", "site");
    check("bun run check:docs", "site");
  } else skip("Site");
  return results;
}

if (import.meta.main) {
  process.chdir(fileURLToPath(new URL("..", import.meta.url)));
  if (process.argv.slice(2).some((arg) => arg !== "--all")) throw Error("Usage: bun scripts/check.mjs [--all]");
  const selected = process.argv.includes("--all")
    ? { server: true, bench: true, jellyfin: true, web: true, site: true }
    : groups(changedPaths());
  const results = runChecks(selected, (command, cwd, env) => {
    console.log("\n>", cwd, command);
    const [bin, ...args] = command.split(" ");
    const result = spawnSync(bin, args, { cwd, env: { ...process.env, ...env }, stdio: "inherit" });
    if (result.error) console.error(result.error.message);
    return result.status === 0;
  });
  console.log();
  for (const [status, label] of results) console.log(status, label);
  if (results.some(([status]) => status === "FAIL")) process.exitCode = 1;
}
