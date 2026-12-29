import { captures, gallery, publish, replaceSection, screenshotError, siteOnly } from "./pr-screenshots.mjs";
import { checkDocuments } from "./check-doc-links.mjs";
import { expect, test } from "bun:test";
import { mkdtempSync, rmSync, writeFileSync, mkdirSync, renameSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { groups, changedPaths, runChecks } from "./check.mjs";
import {
  asItIsNow,
  checkRules,
  git,
  emoji,
  hasTrailer,
  migrationErrors,
  productExample,
  unbuiltTestErrors,
} from "./check-rules.mjs";

test("path groups include shared inputs and API changes", () => {
  expect(groups(["AGENTS.md"])).toMatchObject({ server: false, web: false, site: false });
  expect(groups(["crates/api/src/lib.rs"])).toMatchObject({ server: true, web: true, site: false });
  expect(groups([".sqlx/query.json", "demo/main.ts", "site/src/index.astro"])).toMatchObject({
    server: true,
    web: true,
    site: true,
  });
  expect(groups(["web/src/a.tsx"])).toMatchObject({ server: false, web: true, site: false });
  // The demo's tests compare its notifications with these.
  expect(groups(["crates/i18n/locales/en.json"])).toMatchObject({ server: true, web: true, site: false });
  // The client's tests and the server's share these names.
  expect(groups(["crates/i18n/tests/possessives.json"])).toMatchObject({ server: true, web: true, site: false });
  // The client reads the server's list of countries.
  expect(groups(["crates/live/src/countries.txt"])).toMatchObject({ server: true, web: true, site: false });
  expect(groups([".github/workflows/server.yml"]).server).toBe(true);
});

test("only the tools involved select their checks, including when server files also change", () => {
  const checks = (...paths) => {
    const calls = [];
    runChecks(groups(paths), (cmd) => {
      calls.push(cmd);
      return true;
    });
    return calls.filter((cmd) => /^(cargo|python3|node)/.test(cmd));
  };
  const python = "python3 -m unittest discover -s tools/jellyfin";
  for (const file of [
    "tools/jellyfin/compare.py",
    "tools/jellyfin/expected/history.jsonl",
    "docs/jellyfin-endpoints.md",
    "scripts/jellyfin-comparison.sh",
    ".github/workflows/jellyfin-tests.yml",
    ".github/workflows/jellyfin-comparison.yml",
  ])
    expect(checks(file)).toEqual([python]);
  expect(checks("tools/benchmark-server.mjs", "tools/other/fixture.rs")).toEqual([]);
  const bench = "tools/iroh-bench/src/main.rs";
  const lint = "cargo clippy -p iroh-bench --all-targets --locked -- -D warnings";
  expect(checks(bench)).toEqual([
    "cargo fmt --all --check",
    lint,
    "cargo deny check",
    "node scripts/check-boundaries.mjs",
  ]);
  expect(checks("tools/iroh-bench/Cargo.toml")).toEqual(checks(bench));
  expect(checks(".github/workflows/iroh-bench.yml")).toEqual(checks(bench));
  const server = checks("Cargo.lock");
  expect(server).toContain("cargo nextest run --workspace --test-threads 4");
  const mixed = checks(bench, "Cargo.toml");
  expect(mixed).toContain(lint);
  expect(mixed.filter((cmd) => cmd !== lint)).toEqual(server);
  expect(checks("crates/jellyfin/src/lib.rs")).toEqual([python, ...server]);
  expect(checks("tools/jellyfin/test_compare.py", "crates/db/src/lib.rs")).toEqual([python, ...server]);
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

test("the client's size is checked in both builds, only once the client builds", () => {
  const web = (failing) => {
    const calls = [];
    runChecks({ web: true }, (cmd, cwd) => {
      if (cwd !== ".") calls.push(cwd + " " + cmd);
      return cmd !== failing;
    });
    return calls;
  };
  const demo = ["demo bun run check", "demo bun test"];
  const sizes = ["web bun run check:size", "web bun run check:size:bun"];
  expect(web("bun run check:size")).toEqual(["web bun run check", "web bun run build", ...sizes, ...demo]);
  expect(web("bun run build")).toEqual(["web bun run check", "web bun run build", ...demo]);
});

test("migration order and uniqueness compare numbers, including leading zeros", () => {
  const base = ["db/9_old.sql"];
  expect(migrationErrors(base, [...base, "db/10_next.sql"])).toEqual([]);
  expect(migrationErrors(base, ["db/8_old.sql", "db/10_first.sql", "db/010_second.sql", "db/bad.sql"])).toHaveLength(3);
});

test("a test is refused in a library whose tests aren't built", () => {
  const files = {
    "crates/a/Cargo.toml": '[package]\nname = "a"\n\n[lib]\n# Why.\ntest = false\n\n[dependencies]\n',
    "crates/a/src/lib.rs": '#[cfg(feature = "test-util")]\npub mod testing;\n',
    "crates/a/src/deep/unit.rs": "#[cfg(test)]\nmod tests {\n    #[test]\n    fn a() {}\n}\n",
    "crates/a/src/slow.rs": "    #[tokio::test(start_paused = true)]\n",
    "crates/a/tests/it/main.rs": "#[test]\nfn a() {}\n",
    "crates/b/Cargo.toml": '[lib]\nname = "b"\n\n[[bin]]\ntest = false\n',
    "crates/b/src/lib.rs": "#[test]\nfn b() {}\n",
  };
  expect(unbuiltTestErrors(Object.keys(files), (file) => files[file])).toEqual([
    "crates/a/src/deep/unit.rs has tests that never run. Move them to the crate's tests/it.",
    "crates/a/src/slow.rs has tests that never run. Move them to the crate's tests/it.",
  ]);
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
    writeFileSync("AGENTS.md", "");
    writeFileSync("CLAUDE.md", "@AGENTS.md\n");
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

const guidance = { "AGENTS.md": "", "CLAUDE.md": "@AGENTS.md\n" };
function documentErrors(contents) {
  return checkDocuments(Object.keys(contents), (name) => contents[name]);
}

test("local links resolve from their source with GitHub heading suffixes", () => {
  expect(
    documentErrors({
      ...guidance,
      "docs/A file.md": "# One, *two*\n## One, two\n## One-two-1\n[here](#one-two-1-1)",
      "README.md": [
        "[one][ref] [two](docs/A%20file.md?plain=1#one-two-1) [dir](docs/)",
        "[web](https://example.org) [mail](mailto:name@example.org)",
        "`[example](missing)`",
        "~~~",
        "[example](missing)",
        "~~~",
        "",
        "[ref]: docs/A%20file.md#one-two",
      ].join("\n"),
      "site/src/content/docs/docs/index.mdx": "[guide](/docs/setup/)",
      "docs/sub/guide.md": "[file](../A%20file.md) ![image](../../icon.svg)",
      "icon.svg": "",
    }),
  ).toEqual([]);
});

test("missing documents, case mismatches, images and headings name the source and link", () => {
  expect(
    documentErrors({
      ...guidance,
      "README.md":
        "[spec][ref] [case](agents.md) ![icon](icon.svg) [here](#gone) [there](AGENTS.md#gone) [bad](%ff)\n\n[ref]: specs/gone.md",
    }),
  ).toEqual([
    "README.md links to missing path specs/gone.md",
    "README.md links to missing path agents.md",
    "README.md links to missing path icon.svg",
    "README.md links to missing heading #gone",
    "README.md links to missing heading AGENTS.md#gone",
    "README.md has invalid link %ff",
  ]);
});

test("escapes, HTML, footnotes, email addresses and source lines resolve as they do on GitHub", () => {
  expect(
    documentErrors({
      ...guidance,
      "README.md": [
        '# <img src="icon.svg" alt="Logo"> Bosh',
        "## <code>x</code> & y",
        "[a](foo\\_bar.md) [b](b&amp;c.md) [c](foo\\(1\\).md) <security@example.org>",
        "",
        "[title](#-bosh) [code](#x--y) [old](#old-name) [line](foo_bar.md?plain=1#L10-L12)",
        '<a id="old-name"></a> <a href="foo_bar.md">raw</a>',
        "",
        "Measured on the NAS[^1] and [here][^2], [^Note] and [^3]",
        "",
        "[^1]:  Unverified",
        "[^note]: `Café`",
        "[^3]:",
        "    foo\\_bar",
      ].join("\n"),
      "foo_bar.md": "",
      "b&c.md": "",
      "foo(1).md": "",
      "icon.svg": "",
      "site/src/content/docs/docs/index.mdx": "[relative](../backups/) [section](setup#first) [file](../../guide.md)",
      "site/src/content/guide.md": "",
    }),
  ).toEqual([]);
  expect(
    documentErrors({
      ...guidance,
      "README.md": '<img src="gone.svg"> <a href="gone.md">x</a> [line](AGENTS.md#L10) ![shown](a.png "^title")',
      "site/src/content/docs/docs/index.mdx": "![shot](../gone.png) [here](#gone)",
    }),
  ).toEqual([
    "README.md links to missing path gone.svg",
    "README.md links to missing path gone.md",
    "README.md links to missing heading AGENTS.md#L10",
    "README.md links to missing path a.png",
    "site/src/content/docs/docs/index.mdx links to missing path ../gone.png",
    "site/src/content/docs/docs/index.mdx links to missing heading #gone",
  ]);
});

test("stray tags, footnote marks and odd entities don't hide broken links", () => {
  expect(
    documentErrors({
      ...guidance,
      "README.md": [
        "A <title> element and a <style> one[^1]",
        "",
        "## Later",
        "",
        '<a id="later"></a> [^1](gone.md) [^1](Unver) [^ Top](#missing) [ok](#later) [no](#later-1)',
        '<a href="&#99999999;">odd</a>',
        "",
        "[^1]: Unverified",
      ].join("\n"),
    }),
  ).toEqual([
    "README.md links to missing path gone.md",
    "README.md links to missing path Unver",
    "README.md links to missing heading #missing",
    "README.md links to missing heading #later-1",
    "README.md links to missing path &#99999999;",
  ]);
});

test("instruction files come in pairs and import only their own guidance", () => {
  expect(documentErrors({})).toEqual(["Missing AGENTS.md", "CLAUDE.md must contain only @AGENTS.md"]);
  expect(
    documentErrors({
      ...guidance,
      "web/AGENTS.md": "",
      "site/CLAUDE.md": "@AGENTS.md",
      "crates/example/AGENTS.md": "",
      "crates/example/CLAUDE.md": "@../AGENTS.md",
    }),
  ).toEqual([
    "web/CLAUDE.md must contain only @AGENTS.md",
    "Missing site/AGENTS.md",
    "crates/example/CLAUDE.md must contain only @AGENTS.md",
  ]);
});

test("template instructions and repository-root paths are checked even inside a subdirectory", () => {
  expect(
    documentErrors({
      ...guidance,
      ".github/pull_request_template.md": "<!-- See [rules](../AGENTS.md#gone). -->",
      "docs/test.md": "[exists](/AGENTS.md) [missing](/missing.md)",
    }),
  ).toEqual([
    ".github/pull_request_template.md links to missing heading ../AGENTS.md#gone",
    "docs/test.md links to missing path /missing.md",
  ]);
});

const png = (content) => Buffer.concat([Buffer.from("89504e470d0a1a0a", "hex"), Buffer.from(content)]);

test("visible pull requests need a complete published comparison in Screenshots", () => {
  const dir = mkdtempSync(join(tmpdir(), "shots-"));
  try {
    const urls = new Map();
    const add = (name, content = name) => {
      writeFileSync(join(dir, name), png(content));
      urls.set(name, "https://github.com/user-attachments/assets/" + crypto.randomUUID());
    };
    const addPair = (view) => {
      for (const side of ["before", "after"]) add(side + "-" + view + "-01-home.png");
    };
    const check = (body, site) => screenshotError({ body, labels: [{ name: "visible" }] }, site);
    expect(screenshotError({ body: "", labels: [] })).toBeUndefined();
    expect(check("Waiting for the owner")).toBeTruthy();
    expect(screenshotError({ body: "", labels: [{ name: "visible" }], draft: true })).toBeUndefined();
    addPair("desktop");
    expect(() => captures(dir, true)).toThrow();
    addPair("phone");
    expect(() => captures(dir, false)).toThrow();
    const site = captures(dir, true);
    expect(check(gallery(site, urls), true)).toBeUndefined();
    expect(check(gallery(site, urls))).toBeTruthy();
    addPair("tv");
    add("after-phone-02-new.png");
    const rows = captures(dir, false);
    expect(check(gallery(rows))).toBeTruthy();
    const partial = new Map(urls);
    partial.delete("after-phone-02-new.png");
    expect(check(gallery(rows, partial))).toContain("local files");
    const published = gallery(rows, urls);
    expect(published).toContain("New state");
    expect(check(published)).toBeUndefined();
    expect(check("<!--" + published + "-->")).toBeTruthy();
    expect(check(published.replace("after phone 01 home", "after phone 02 home"))).toBeTruthy();
    const body = "Intro\n\n## Screenshots\n\nWaiting\n\n## Reviews\n\nDone";
    expect(replaceSection(body, published)).toBe("Intro\n\n" + published + "## Reviews\n\nDone");
    expect(replaceSection("## Screenshots\nold\n# Follow-up", published)).toBe(published + "# Follow-up");
    expect(replaceSection("Intro\n\n## Screenshots", published)).toBe("Intro\n\n" + published);
    expect(() => replaceSection("Intro", published)).toThrow();
    const hidden = "<!--\n## Screenshots\nold\n-->\n\n";
    expect(() => replaceSection(hidden + "## Reviews", published)).toThrow();
    expect(replaceSection(hidden + "## Screenshots\n\n## Reviews", published)).toBe(hidden + published + "## Reviews");
    expect(check("<!--\n" + published)).toBeTruthy();
    expect(check("Skips an open `<!--` marker, or <!-- here\n\n" + published)).toBeUndefined();
    expect(check("- item\n  <!-- note -->\n\n" + published)).toBeUndefined();
    // Each device a state has needs the same sides.
    add("before-desktop-03-menu.png");
    add("after-desktop-03-menu.png");
    expect(captures(dir, false)).toHaveLength(5);
    add("after-tv-03-menu.png");
    expect(() => captures(dir, false)).toThrow("tv 03-menu");
    add("before-tv-03-menu.png");
    // A state can be unchanged, but not all of them.
    for (const view of ["desktop", "tv"]) add("before-" + view + "-03-menu.png", "after-" + view + "-03-menu.png");
    expect(captures(dir, false).map((row) => row.state)).toEqual([
      "01-home",
      "01-home",
      "01-home",
      "02-new",
      "03-menu",
      "03-menu",
    ]);
    for (const view of ["desktop", "phone", "tv"])
      add("before-" + view + "-01-home.png", "after-" + view + "-01-home.png");
    expect(() => captures(dir, false)).toThrow("the same in every comparison");
    add("unreviewed.png");
    expect(() => captures(dir, false)).toThrow();
  } finally {
    rmSync(dir, { recursive: true, force: true });
  }
});

test("a pull request is checked as it is now, at the commits checked out", () => {
  const was = { number: 7, body: "", labels: [], draft: true, state: "open", head: { sha: "a" } };
  const event = { ...was, base: { sha: "b", repo: { full_name: "owner/name" } } };
  const now = { number: 7, body: "Done", labels: [{ name: "visible" }], draft: false, state: "closed" };
  const asked = [];
  const get = (path) => {
    asked.push(path);
    return JSON.stringify({ ...now, head: { sha: "newer" } });
  };
  expect(asItIsNow(event, get)).toEqual({ ...event, ...now });
  expect(asked).toEqual(["repos/owner/name/pulls/7"]);
  // GitHub may not answer at first.
  let answers = 0;
  const slow = (path) => {
    if (++answers < 4) throw Error("502");
    return get(path);
  };
  expect(asItIsNow(event, slow, 0).state).toBe("closed");
  answers = -9;
  expect(() => asItIsNow(event, slow, 0)).toThrow("502");
  expect(answers).toBe(-5);
  expect(asItIsNow(undefined, get)).toBeUndefined();
});

test("only the public website leaves out TV", () => {
  expect(siteOnly(["site/src/pages/index.astro", "specs/web.md"])).toBe(true);
  expect(siteOnly(["site/src/content/docs/docs/index.mdx", "web/src/a.tsx"])).toBe(false);
  expect(siteOnly(["mockups/web/index.html"])).toBe(false);
  expect(siteOnly(["site/src/pages/index.astro", "crates/api/src/lib.rs"])).toBe(false);
  expect(siteOnly(["site/src/pages/index.astro", "crates/api/tests/it/main.rs"])).toBe(true);
  expect(siteOnly(["crates/i18n/locales/en.json", "site/src/content/docs/docs/index.mdx"])).toBe(false);
});

// GitHub as gh shows it: it uploads first, then saves the whole description.
function fakePull(body, meanwhile = {}, fail, older = []) {
  const versions = [body, ...older];
  let edits = 0;
  const gh = (args, options) => {
    if (args[0] === "repo") return "owner/name\n";
    if (args[0] === "api")
      return JSON.stringify({
        data: {
          repository: {
            pullRequest: {
              userContentEdits: { nodes: versions.map((diff, i) => ({ id: versions.length - i, diff })) },
            },
          },
        },
      });
    if (args[1] === "view") return JSON.stringify({ body: versions[0], headRefOid: "head", state: "OPEN" });
    let input = options.input;
    // Nothing reached GitHub.
    if (fail === "unsaved" && ++edits) throw Error("not signed in");
    for (const [i, arg] of args.entries())
      if (arg === "--attach")
        input = input.replaceAll(
          "(" + args[i + 1] + ")",
          "(https://github.com/user-attachments/assets/" + crypto.randomUUID() + ")",
        );
    if (fail === ++edits) input = input.replace(/https:[^)]+/, args[args.indexOf("--attach") + 1]);
    const other = meanwhile[edits];
    if (other) versions.unshift(other(versions[0]));
    // GitHub records no version when the text stays the same.
    if (input !== versions[0]) versions.unshift(input);
    if (fail === edits) throw Error("1 of 50 failed");
    return "";
  };
  return { gh, body: () => versions[0], edits: () => edits };
}

test("publishing keeps what others write in the description during the upload", () => {
  const rows = Array.from({ length: 60 }, (_, i) => ({
    state: String(i + 1).padStart(2, "0") + "-tv-pin",
    view: "desktop",
    after: "after-desktop-" + String(i + 1).padStart(2, "0") + "-tv-pin.png",
  }));
  rows[0].before = "before-desktop-01-tv-pin.png";
  const start = "Intro\n\n## Screenshots\n\nWaiting\n\n## Reviews\n\nNone";
  const quiet = fakePull(start);
  expect(publish("1", ".", rows, "head", quiet.gh)).toBe(61);
  expect(quiet.edits()).toBe(2);
  expect(quiet.body()).not.toContain("(after-");
  expect(quiet.body()).toContain("| TV pin · Desktop |");
  for (const during of [1, 2]) {
    const busy = fakePull(start, { [during]: (body) => body.replace("None", "Round 1") });
    publish("1", ".", rows, "head", busy.gh);
    expect(busy.body()).toEndWith("## Reviews\n\nRound 1");
    expect(busy.body()).toStartWith("Intro\n\n## Screenshots");
    expect(busy.body().match(/user-attachments/g)).toHaveLength(61);
  }
  // A second edit while the first is put back, based on what the script saved over it.
  const twice = fakePull(start, {
    1: (body) => body.replace("None", "Round 1"),
    2: (body) => body.replace("None", "Round 2"),
  });
  publish("1", ".", rows, "head", twice.gh);
  expect(twice.body()).toEndWith("Round 2");
  // An approval of the screenshots being replaced isn't put back.
  const approved = fakePull(start, { 1: (body) => body.replace(/Waiting[^\n]*/, "Approved.") });
  publish("1", ".", rows, "head", approved.gh);
  expect(approved.body()).toContain("Waiting for the owner.");
  // A failure that saved nothing changes nothing, though the old screenshots are still there.
  const small = rows.slice(0, 3);
  const again = fakePull(start);
  publish("1", ".", small, "head", again.gh);
  const edited = again.body().replace("None", "Round 1");
  const unsaved = fakePull(edited, {}, "unsaved", [again.body()]);
  expect(() => publish("1", ".", small, "head", unsaved.gh)).toThrow("not signed in");
  expect(unsaved.body()).toBe(edited);
  expect(unsaved.edits()).toBe(1);
  const broken = fakePull(start, { 1: (body) => body.replace("None", "Round 1") }, 1);
  expect(() => publish("1", ".", rows, "head", broken.gh)).toThrow("1 of 50 failed");
  expect(broken.body()).toEndWith("Round 1");
  expect(() => publish("1", ".", rows, "other", quiet.gh)).toThrow("current head");
});
