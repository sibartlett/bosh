import { afterEach, expect, test } from "bun:test";
import { execFileSync, spawnSync } from "node:child_process";
import { createHash } from "node:crypto";
import { mkdirSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import {
  APPROVAL,
  approvalErrors,
  changelogSections,
  checkErrors,
  CHECKS,
  checksums,
  compareVersions,
  crates,
  currentVersion,
  files,
  imageName,
  moveUnreleased,
  newestRun,
  notesPage,
  otherTags,
  parseVersion,
  prepare,
  publishedAs,
  releasedVersions,
  releaseErrors,
  releaseFiles,
  releaseNotes,
  setVersion,
  trialVersion,
  versionErrors,
} from "./release.mjs";

const repository = fileURLToPath(new URL("..", import.meta.url));
const versions = (...texts) => texts.map(parseVersion);
const readWorkflow = (file) => Bun.YAML.parse(readFileSync(join(repository, ".github/workflows", file), "utf8"));

const folders = [];
function folder() {
  const made = mkdtempSync(join(tmpdir(), "bosh-release-"));
  folders.push(made);
  return made;
}
afterEach(() => {
  for (const made of folders.splice(0)) rmSync(made, { recursive: true, force: true });
});

/** A repository with two crates, a tool with a version of its own and a dependency named like neither. */
function sample(changelog = "# Changelog\n\n## [Unreleased]\n\n### Added\n\n- A thing.\n") {
  const root = folder();
  for (const [name, version] of [
    ["api", "version.workspace = true"],
    ["bosh", "version.workspace = true"],
  ]) {
    mkdirSync(join(root, "crates", name), { recursive: true });
    writeFileSync(join(root, "crates", name, "Cargo.toml"), `[package]\nname = "${name}"\n${version}\n`);
  }
  writeFileSync(
    join(root, "Cargo.toml"),
    '[workspace]\nmembers = ["crates/*"]\n\n[workspace.package]\nversion = "0.0.0"\n\n[workspace.dependencies]\nurl = { version = "0.0.0" }\n',
  );
  writeFileSync(
    join(root, "Cargo.lock"),
    [
      '[[package]]\nname = "api"\nversion = "0.0.0"\n',
      '[[package]]\nname = "bosh"\nversion = "0.0.0"\ndependencies = [\n "api",\n]\n',
      '[[package]]\nname = "iroh-bench"\nversion = "0.0.0"\n',
      '[[package]]\nname = "url"\nversion = "0.0.0"\nsource = "registry+https://github.com/rust-lang/crates.io-index"\n',
    ].join("\n"),
  );
  writeFileSync(
    join(root, "crates/api/openapi.json"),
    `${JSON.stringify({ openapi: "3.1.0", info: { title: "Bosh", version: "0.0.0" }, version: "0.0.0" }, null, 2)}\n`,
  );
  writeFileSync(join(root, "CHANGELOG.md"), changelog);
  // As Finder leaves.
  writeFileSync(join(root, "crates/.DS_Store"), "");
  return root;
}

test("versions are three numbers and may end in a beta or a release candidate", () => {
  expect(parseVersion("1.3.0-beta.2")).toMatchObject({
    major: 1,
    minor: 3,
    patch: 0,
    pre: { kind: "beta", number: 2 },
  });
  for (const text of [
    "v1.0.0",
    "1.0",
    "01.0.0",
    "1.0.0-beta",
    "1.0.0-beta.0",
    "1.0.0-alpha.1",
    "1.0.0+1",
    "1.0.0\n",
    "",
  ])
    expect(() => parseVersion(text)).toThrow("isn't a version");
});

test("a pre-release comes before its version, and numbers aren't compared as text", () => {
  const order = [
    "0.1.0-beta.2",
    "0.1.0-beta.10",
    "0.1.0-rc.1",
    "0.1.0",
    "0.1.1-beta.1",
    "0.1.1",
    "0.2.0",
    "0.10.0",
    "1.0.0",
  ];
  expect(versions(...order.toReversed()).toSorted(compareVersions)).toEqual(versions(...order));
});

test("this repository's files agree on the version, and its changelog can be read", () => {
  expect(versionErrors(repository)).toEqual([]);
  expect(crates(repository)).toContain("bosh");
  expect(crates(repository)).toContain("transcoder");
  expect(crates(repository)).not.toContain("iroh-bench");
  expect(changelogSections(readFileSync(join(repository, "CHANGELOG.md"), "utf8"))[0].name).toBe("Unreleased");
});

test("setting the version changes the repository's own packages and nothing else", () => {
  const root = sample();
  setVersion(root, "0.1.0-beta.1");
  expect(currentVersion(root)).toBe("0.1.0-beta.1");
  expect(versionErrors(root)).toEqual([]);
  const at = (file) => readFileSync(join(root, file), "utf8");
  expect(at("Cargo.toml")).toContain('url = { version = "0.0.0" }');
  expect(at("Cargo.lock").match(/"0\.1\.0-beta\.1"/g)).toHaveLength(2);
  expect(at("Cargo.lock")).toContain('name = "iroh-bench"\nversion = "0.0.0"');
  expect(at("Cargo.lock")).toContain('name = "url"\nversion = "0.0.0"\nsource');
  expect(JSON.parse(at("crates/api/openapi.json"))).toMatchObject({
    info: { version: "0.1.0-beta.1" },
    version: "0.0.0",
  });
});

test("a file that kept another version is named", () => {
  const root = sample();
  const lock = join(root, "Cargo.lock");
  writeFileSync(
    lock,
    readFileSync(lock, "utf8").replace('name = "bosh"\nversion = "0.0.0"', 'name = "bosh"\nversion = "0.0.9"'),
  );
  expect(versionErrors(root)).toEqual(["Cargo.lock's bosh says 0.0.9, and Cargo.toml 0.0.0"]);
});

test("a final version takes what was under Unreleased, and a pre-release leaves it there", () => {
  const root = sample();
  const changelog = () => readFileSync(join(root, "CHANGELOG.md"), "utf8");
  const before = changelog();
  prepare(root, "0.1.0-beta.1", "2027-01-30");
  expect(changelog()).toBe(before);
  expect(releaseNotes(changelog(), parseVersion("0.1.0-beta.1"))).toBe("### Added\n\n- A thing.");
  prepare(root, "0.1.0", "2027-01-31");
  expect(changelog()).toBe("# Changelog\n\n## [Unreleased]\n\n## [0.1.0] - 2027-01-31\n\n### Added\n\n- A thing.\n");
  expect(releaseNotes(changelog(), parseVersion("0.1.0"))).toBe("### Added\n\n- A thing.");
  expect(currentVersion(root)).toBe("0.1.0");
});

test("nothing changes when a version can't be prepared", () => {
  const root = sample("## [Unreleased]\n\n<!-- Nothing yet. -->\n");
  expect(() => prepare(root, "0.1.0", "2027-01-31")).toThrow("nothing under Unreleased");
  expect(() => prepare(root, "0.1.0-beta.1", "2027-01-31")).toThrow("nothing under Unreleased");
  expect(() => prepare(root, "0.0.0", "2027-01-31")).toThrow("isn't above 0.0.0");
  expect(currentVersion(root)).toBe("0.0.0");
});

test("the changelog must say what is released, and leave nothing out", () => {
  const text = "## [Unreleased]\n\n- Later.\n\n## [0.1.0] - 2027-01-31\n\n- First.\n";
  expect(() => releaseNotes(text, parseVersion("0.1.0"))).toThrow("still has changes under Unreleased");
  expect(() => releaseNotes(text, parseVersion("0.1.1"))).toThrow("no notes for 0.1.1");
  expect(() => releaseNotes("## [0.1.0] - 2027-01-31\n\n- First.\n", parseVersion("0.1.0"))).toThrow(
    'no "## [Unreleased]"',
  );
  expect(() => moveUnreleased(text, "0.1.0", "2027-02-01")).toThrow("already has 0.1.0");
  expect(() => changelogSections("## 0.1.0\n")).toThrow("should be");
});

test("only the newest final version is latest, and versions 0 have no tag for all of 0.x", () => {
  const as = (text, ...released) => publishedAs(parseVersion(text), versions(...released));
  expect(as("0.1.0", "0.1.0-beta.1")).toEqual({ latest: true, tags: ["0.1.0", "0.1", "latest", "beta"] });
  expect(as("1.3.2", "0.9.0", "1.3.1", "1.2.9")).toEqual({
    latest: true,
    tags: ["1.3.2", "1.3", "1", "latest", "beta"],
  });
  // A pre-release of the next version doesn't hold them back.
  expect(as("1.3.2", "1.3.1", "1.4.0-beta.1")).toEqual({ latest: true, tags: ["1.3.2", "1.3", "1", "latest"] });
});

test("a fix to an older version moves only its own tags", () => {
  const as = (text, ...released) => publishedAs(parseVersion(text), versions(...released));
  expect(as("0.1.5", "0.1.4", "0.2.0")).toEqual({ latest: false, tags: ["0.1.5", "0.1"] });
  expect(as("1.2.9", "1.2.8", "1.3.0")).toEqual({ latest: false, tags: ["1.2.9", "1.2"] });
  expect(as("1.9.1", "1.9.0", "2.0.0")).toEqual({ latest: false, tags: ["1.9.1", "1.9", "1"] });
});

test("a final version moves beta when it's the newest of all", () => {
  const moves = (text, ...released) => publishedAs(parseVersion(text), versions(...released)).tags.includes("beta");
  expect(moves("0.2.0", "0.1.0", "0.2.0-beta.1", "0.2.0-rc.1")).toBe(true);
  expect(moves("0.2.1", "0.2.0", "0.2.0-beta.1")).toBe(true);
  // The latest there is, but older than the next version's beta.
  expect(moves("0.1.5", "0.1.4", "0.2.0-beta.1")).toBe(false);
  // Newer than the last beta, which 0.2.0 has moved the tag past.
  expect(moves("0.1.5", "0.1.4", "0.1.0-beta.1", "0.2.0")).toBe(false);
});

test("a pre-release moves only beta, and only forward", () => {
  const as = (text, ...released) => publishedAs(parseVersion(text), versions(...released));
  expect(as("0.1.0-beta.1")).toEqual({ latest: false, tags: ["0.1.0-beta.1", "beta"] });
  expect(as("1.3.0-rc.1", "1.2.0", "1.3.0-beta.4")).toEqual({ latest: false, tags: ["1.3.0-rc.1", "beta"] });
  expect(as("0.1.5-beta.1", "0.1.4", "0.2.0")).toEqual({ latest: false, tags: ["0.1.5-beta.1"] });
  expect(as("0.1.5-beta.1", "0.1.4", "0.2.0-beta.1")).toEqual({ latest: false, tags: ["0.1.5-beta.1"] });
});

test("the branch, the tag and the version must match", () => {
  const released = releasedVersions([
    { name: "v0.1.0", commit: "a" },
    { name: "v0.1.2", commit: "b" },
    { name: "0.9.0", commit: "c" },
    { name: "vnext", commit: "d" },
  ]);
  expect(released.map((v) => v.text)).toEqual(["0.1.0", "0.1.2"]);
  const errors = (text, branch, commit = "z") =>
    releaseErrors({ version: parseVersion(text), branch, commit, released });
  expect(errors("0.1.3", "release/0.1")).toEqual([]);
  expect(errors("0.1.3-beta.1", "release/0.1")).toEqual([]);
  expect(errors("0.2.0", "release/0.1")).toEqual(["0.2.0 is released from release/0.2, not release/0.1"]);
  expect(errors("0.1.3", "main")).toHaveLength(1);
  expect(errors("0.1.2", "release/0.1")).toEqual(["v0.1.2 is already a tag, on b"]);
  expect(errors("0.1.2", "release/0.1", "b")).toEqual([]);
  expect(errors("0.1.1", "release/0.1")).toEqual(["0.1.1 comes before 0.1.2, which is already a tag"]);
  expect(errors("0.1.2-beta.1", "release/0.1")).toHaveLength(1);
});

test("a dry run away from a release branch is of the next minor version", () => {
  expect(trialVersion("0.0.0")).toBe("0.1.0-beta.1");
  expect(trialVersion("1.3.2")).toBe("1.4.0-beta.1");
});

test("the approval's environment must be there, limited to release branches, with reviewers", () => {
  const environment = (policy, ...reviewers) => ({
    deployment_branch_policy: policy,
    protection_rules: reviewers.length ? [{ type: "required_reviewers", reviewers }] : [],
  });
  const custom = { protected_branches: false, custom_branch_policies: true };
  const branches = (...names) => ({ branch_policies: names.map((name) => ({ name, type: "branch" })) });
  expect(approvalErrors(null)).toEqual(["There is no environment named release"]);
  expect(approvalErrors(environment(null), branches())).toHaveLength(2);
  expect(approvalErrors(environment(custom), branches("release/*"))).toHaveLength(1);
  const reviewed = (policy, policies) => approvalErrors(environment(policy, { type: "User" }), policies);
  expect(reviewed(custom, branches("release/*"))).toEqual([]);
  expect(reviewed(custom, branches("release/*", "*"))).toHaveLength(1);
  expect(reviewed(custom, branches())).toHaveLength(1);
  expect(reviewed(custom, { branch_policies: [{ name: "release/*", type: "tag" }] })).toHaveLength(1);
  expect(reviewed({ protected_branches: true, custom_branch_policies: false }, branches("release/*"))).toHaveLength(1);
});

test("a release's builds are given no secrets", () => {
  const { jobs } = readWorkflow("release.yml");
  expect(jobs.build.secrets).toBeUndefined();
  const builds = readFileSync(join(repository, ".github/workflows/build-packages.yml"), "utf8");
  expect(builds).not.toContain("secrets.");
});

test("the job that waits for approval names the environment that was looked at", () => {
  const workflow = readWorkflow("release.yml");
  expect(workflow.jobs.attest.environment).toBe(APPROVAL);
  expect(workflow.jobs.publish.needs).toEqual(expect.arrayContaining(["attest", "confirm"]));
  expect(workflow.jobs.confirm.needs).toContain("attest");
});

test("what is published as the latest is decided after the approval", () => {
  const workflow = readWorkflow("release.yml");
  expect(Object.keys(workflow.jobs.plan.outputs)).not.toContain("latest");
  const env = Object.assign({}, ...workflow.jobs.publish.steps.map((step) => step.env ?? {}));
  expect(env.LATEST).toContain("needs.confirm.outputs.latest");
  expect(env.TAGS).toContain("needs.confirm.outputs.image-tags");
});

test("a pull request's run doesn't count, as it tested the branch merged with another", () => {
  const dispatched = { event: "workflow_dispatch", conclusion: "failure" };
  expect(newestRun({ workflow_runs: [{ event: "pull_request", conclusion: "success" }, dispatched] })).toBe(dispatched);
  expect(newestRun({ workflow_runs: [{ event: "pull_request", conclusion: "success" }] })).toBeUndefined();
  expect(newestRun(null)).toBeUndefined();
});

test("the other version tags are listed as the publish job lists them", () => {
  const tags = ["v0.2.0", "v0.1.0", "vnext", "other", "v0.10.0"].map((name) => ({ name }));
  expect(otherTags(tags, "v0.2.0")).toBe("v0.1.0 v0.10.0 vnext");
  expect(otherTags([], "v0.1.0")).toBe("");
});

test("each check that hasn't passed on the commit is named, with how to run it", () => {
  const passed = Object.fromEntries(CHECKS.map((file) => [file, { status: "completed", conclusion: "success" }]));
  expect(checkErrors(passed, "release/0.1")).toEqual([]);
  expect(
    checkErrors(
      { ...passed, "web.yml": { status: "in_progress", conclusion: null }, "server.yml": undefined },
      "release/0.1",
    ),
  ).toEqual([
    "server.yml hasn't passed on this commit (not run): gh workflow run server.yml --ref release/0.1",
    "web.yml hasn't passed on this commit (in_progress): gh workflow run web.yml --ref release/0.1",
  ]);
});

test("setting a version starts each of those checks when it's pushed to a release branch", () => {
  // What setVersion writes. A pre-release leaves the changelog as it is.
  const changed = ["Cargo.toml", "Cargo.lock", "crates/api/openapi.json"];
  for (const file of CHECKS) {
    const { push } = readWorkflow(file).on;
    expect(push.branches).toEqual(["main", "release/**"]);
    expect(changed.some((path) => push.paths.some((pattern) => new Bun.Glob(pattern).match(path)))).toBe(true);
  }
});

test("the files are the release's, each as its build job made it", () => {
  const sum = (n) => String(n).repeat(64).slice(0, 64);
  const names = releaseFiles("0.1.0");
  expect(names).toContain("bosh-0.1.0-linux-x86_64-static.tar.gz");
  expect(names).toContain("bosh-0.1.0-synology-x86_64.spk");
  const files = new Map(names.map((name, i) => [name, sum(i)]));
  const built = names.map((name, i) => `${sum(i)}  ${name}`);
  expect(checksums("0.1.0", files, `${built.join("\n")}\n\n`)).toBe(`${built.join("\n")}\n`);
  expect(() => checksums("0.1.0", files, built.slice(1).join("\n"))).toThrow("didn't say its checksum");
  expect(() => checksums("0.1.0", new Map(files).set(names[0], sum(9)), built.join("\n"))).toThrow(
    "isn't the file its build",
  );
  expect(() => checksums("0.1.0", new Map([...files].slice(1)), built.join("\n"))).toThrow(`${names[0]} wasn't built`);
  expect(() => checksums("0.1.0", new Map(files).set("extra.zip", sum(9)), built.join("\n"))).toThrow(
    "extra.zip isn't one",
  );
  expect(() => checksums("0.1.0", files, "not a checksum")).toThrow("isn't a file's checksum");
});

test("the API's document joins the files as committed, and a dry run's says the version it builds", () => {
  const root = sample();
  const document = "bosh-0.1.0-openapi.json";
  const sum = (text) => createHash("sha256").update(text).digest("hex");
  const built = releaseFiles("0.1.0").filter((name) => name !== document);
  const downloaded = () => {
    const out = folder();
    for (const name of built) writeFileSync(join(out, name), name);
    return out;
  };
  const env = { VERSION: "0.1.0", DIGESTS: built.map((name) => `${sum(name)}  ${name}\n`).join("") };
  const dryRun = downloaded();
  files(root, dryRun, env);
  setVersion(root, "0.1.0");
  const out = downloaded();
  files(root, out, env);
  const committed = readFileSync(join(root, "crates/api/openapi.json"), "utf8");
  for (const made of [out, dryRun]) expect(readFileSync(join(made, document), "utf8")).toBe(committed);
  expect(readFileSync(join(out, "SHA256SUMS"), "utf8")).toBe(`${env.DIGESTS}${sum(committed)}  ${document}\n`);
  // One that a build job made isn't taken for it, nor its checksum.
  const other = { ...env, DIGESTS: `${env.DIGESTS}${sum("other")}  ${document}\n` };
  expect(() => files(root, downloaded(), other)).toThrow(`${document} isn't the file its build job made`);
  const extra = downloaded();
  writeFileSync(join(extra, document), "other");
  expect(() => files(root, extra, env)).toThrow("EEXIST");
});

test("the notes end with the image, the API's document and how to check a download, by the repository's name", () => {
  expect(imageName("Some-Org/Bosh")).toBe("ghcr.io/some-org/bosh");
  const page = notesPage("- First.", "0.1.0", "Some-Org/Bosh");
  expect(page).toStartWith("- First.\n");
  expect(page).toContain("`ghcr.io/some-org/bosh:0.1.0`");
  expect(page).toContain("`bosh-0.1.0-openapi.json`");
  expect(page).toContain("gh attestation verify <file> --repo Some-Org/Bosh");
});

// The Synology package's version, in numbers alone as DSM takes it, around
// stand-ins for the programs.
test.if(process.platform !== "win32")("a Synology package has a version DSM takes, and its file the release's", () => {
  const out = folder();
  const build = (version, env = {}) => {
    const release = join(folder(), `bosh-${version}-linux-x86_64-static`);
    mkdirSync(release);
    for (const file of ["bosh", "bosh-transcoder", "LICENSE.txt", "LICENSING.md", "README.md"])
      writeFileSync(join(release, file), file);
    const { BOSH_SPK_BUILD: _build, ...rest } = process.env;
    return spawnSync(join(repository, "scripts/build-spk.sh"), [release, out], {
      env: { ...rest, ...env },
      encoding: "utf8",
    });
  };
  const info = (file) => execFileSync("tar", ["-xOf", join(out, file), "INFO"], { encoding: "utf8" });
  expect(build("0.0.0", { BOSH_SPK_BUILD: "123" }).status).toBe(0);
  expect(info("bosh-0.0.0-synology-x86_64.spk")).toContain('version="0.0.0-123"');
  expect(build("0.1.0", { BOSH_SPK_BUILD: "7" }).status).toBe(0);
  expect(info("bosh-0.1.0-synology-x86_64.spk")).toContain('version="0.1.0-7"');
  expect(build("0.2.0-beta.1", { BOSH_SPK_BUILD: "8" }).status).toBe(0);
  expect(info("bosh-0.2.0-beta.1-synology-x86_64.spk")).toContain('version="0.2.0-8"');
  expect(build("0.2.0-beta.1").stderr).toContain("needs a build number");
});
