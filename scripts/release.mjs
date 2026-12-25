// Versions, the changelog and what a release is made of (docs/RELEASING.md).
// Runs with bun or node, with no packages installed.
//
//   bun scripts/release.mjs                    the version, and whether every file agrees on it
//   bun scripts/release.mjs set 0.1.0          sets the version in every file that has it
//   bun scripts/release.mjs prepare 0.1.0      sets it and, for a final version, moves the changelog's
//                                              Unreleased under it
//
// The Release workflow (.github/workflows/release.yml) runs the other two:
//
//   node scripts/release.mjs plan              what this commit would release, and what stops it
//   node scripts/release.mjs files <folder>    adds the API's document to the built files,
//                                              checks them and writes their SHA256SUMS
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { appendFileSync, existsSync, readdirSync, readFileSync, realpathSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";

// ---- Versions (specs/practices.md#versions) --------------------------------

const VERSION = /^(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)(?:-(beta|rc)\.([1-9]\d*))?$/;

export function parseVersion(text) {
  const found = text.match(VERSION);
  if (!found) throw Error(`${text} isn't a version: use 1.2.3, 1.2.3-beta.1 or 1.2.3-rc.1`);
  const [major, minor, patch] = found.slice(1, 4).map(Number);
  return { text, major, minor, patch, pre: found[4] ? { kind: found[4], number: Number(found[5]) } : null };
}

/** Below zero when `a` comes before `b`. A pre-release comes before its version. */
export function compareVersions(a, b) {
  for (const part of ["major", "minor", "patch"]) if (a[part] !== b[part]) return a[part] - b[part];
  if (!a.pre || !b.pre) return (a.pre ? 0 : 1) - (b.pre ? 0 : 1);
  if (a.pre.kind !== b.pre.kind) return a.pre.kind < b.pre.kind ? -1 : 1;
  return a.pre.number - b.pre.number;
}

// Cargo.toml's version is the one the others repeat. The crates and the
// programs take it from there, the archives, the image and the Synology
// package from the programs' build, and the web client from the server.
const MANIFEST = "Cargo.toml";
const LOCK = "Cargo.lock";
const API = "crates/api/openapi.json";
const CHANGELOG = "CHANGELOG.md";

const workspaceVersion = /(\[workspace\.package\]\nversion = ")([^"]*)(")/;
const apiVersion = /("info": \{[^]*?\n {4}"version": ")([^"]*)(")/;

function replaceIn(text, pattern, version, file) {
  if (!pattern.test(text)) throw Error(`${file} has no version where it was expected`);
  return text.replace(pattern, (_, before, _old, after) => before + version + after);
}

/** The lock file's entry for one of the repository's own crates (one from elsewhere has a source). */
const lockEntry = (name) => new RegExp(`(\\[\\[package\\]\\]\nname = "${name}"\nversion = ")([^"]*)("\n(?!source))`);

/** The crates that take the workspace's version. The bench tool has one of its own. */
export function crates(root) {
  return readdirSync(join(root, "crates"))
    .map((folder) => join(root, "crates", folder, "Cargo.toml"))
    .filter((manifest) => existsSync(manifest))
    .map((manifest) => readFileSync(manifest, "utf8"))
    .filter((manifest) => /^version\.workspace = true$/m.test(manifest))
    .map((manifest) => manifest.match(/^name = "(.*)"$/m)[1]);
}

const read = (root, file) => readFileSync(join(root, file), "utf8");

export function currentVersion(root) {
  const found = read(root, MANIFEST).match(workspaceVersion);
  if (!found) throw Error(`${MANIFEST} has no [workspace.package] version`);
  return found[2];
}

export function setVersion(root, version) {
  parseVersion(version);
  const manifest = replaceIn(read(root, MANIFEST), workspaceVersion, version, MANIFEST);
  let lock = read(root, LOCK);
  for (const name of crates(root)) lock = replaceIn(lock, lockEntry(name), version, `${LOCK}'s ${name}`);
  const api = replaceIn(read(root, API), apiVersion, version, API);
  // Written once every one of them is known to be right.
  writeFileSync(join(root, MANIFEST), manifest);
  writeFileSync(join(root, LOCK), lock);
  writeFileSync(join(root, API), api);
}

/** The files whose version isn't Cargo.toml's. */
export function versionErrors(root) {
  const version = currentVersion(root);
  const errors = [];
  const compare = (what, found) => {
    if (found !== version) errors.push(`${what} says ${found ?? "no version"}, and ${MANIFEST} ${version}`);
  };
  const lock = read(root, LOCK);
  for (const name of crates(root)) compare(`${LOCK}'s ${name}`, lock.match(lockEntry(name))?.[2]);
  compare(API, read(root, API).match(apiVersion)?.[2]);
  return errors;
}

// ---- The changelog ---------------------------------------------------------

/** Its sections in order, by the name in brackets. */
export function changelogSections(text) {
  const headings = [...text.matchAll(/^## (.*)$/gm)];
  return headings.map((heading, i) => {
    const found = heading[1].match(/^\[(Unreleased)\]$|^\[([^\]]+)\] - (\d{4}-\d{2}-\d{2})$/);
    if (!found) throw Error(`${CHANGELOG}: "${heading[0]}" should be "## [Unreleased]" or "## [1.2.3] - 2027-01-31"`);
    const start = heading.index + heading[0].length;
    const body = text.slice(start, headings[i + 1]?.index);
    return { name: found[1] ?? found[2], start, body: body.replace(/<!--[^]*?-->/g, "").trim() };
  });
}

/** Moves what's under Unreleased beneath `version`, and leaves Unreleased empty above it. */
export function moveUnreleased(text, version, date) {
  const sections = changelogSections(text);
  const unreleased = sections[0];
  if (unreleased?.name !== "Unreleased") throw Error(`${CHANGELOG} doesn't start with "## [Unreleased]"`);
  if (sections.some((s) => s.name === version)) throw Error(`${CHANGELOG} already has ${version}`);
  if (!unreleased.body) throw Error(`${CHANGELOG} has nothing under Unreleased to release`);
  return `${text.slice(0, unreleased.start)}\n\n## [${version}] - ${date}${text.slice(unreleased.start)}`;
}

/**
 * What a version's notes say. A final version has a section of its own. A
 * pre-release has none: its notes are Unreleased as it stands, so the final
 * version's have everything since the last one.
 */
export function releaseNotes(text, version) {
  const sections = changelogSections(text);
  const unreleased = sections.find((s) => s.name === "Unreleased")?.body;
  if (unreleased === undefined) throw Error(`${CHANGELOG} has no "## [Unreleased]"`);
  if (version.pre) {
    if (!unreleased) throw Error(`${CHANGELOG} has nothing under Unreleased, which a pre-release's notes are`);
    return unreleased;
  }
  const section = sections.find((s) => s.name === version.text);
  if (!section?.body) throw Error(`${CHANGELOG} has no notes for ${version.text}`);
  if (unreleased)
    throw Error(`${CHANGELOG} still has changes under Unreleased, which ${version.text}'s notes leave out`);
  return section.body;
}

export function prepare(root, text, date) {
  const version = parseVersion(text);
  if (compareVersions(version, parseVersion(currentVersion(root))) <= 0)
    throw Error(`${text} isn't above ${currentVersion(root)}, the version in ${MANIFEST}`);
  const changelog = read(root, CHANGELOG);
  // First, so a changelog that isn't ready leaves every file as it was.
  const moved = version.pre ? changelog : moveUnreleased(changelog, text, date);
  releaseNotes(moved, version);
  setVersion(root, text);
  writeFileSync(join(root, CHANGELOG), moved);
}

// ---- The plan --------------------------------------------------------------

/**
 * What a version is published as, given the versions there are. A pre-release
 * never moves `latest`, nor does a fix to an older version. `beta` is the
 * newest of all, so whoever follows it gets the final version after the last
 * beta. A version 0 has no tag for the whole of 0.x, where a minor version can
 * change anything.
 */
export function publishedAs(version, released) {
  const newest = (others) => others.every((other) => compareVersions(other, version) < 0);
  const finals = released.filter((other) => !other.pre);
  const latest = !version.pre && newest(finals);
  const tags = [version.text];
  if (!version.pre) {
    const major = finals.filter((other) => other.major === version.major);
    if (newest(major.filter((other) => other.minor === version.minor))) tags.push(`${version.major}.${version.minor}`);
    if (version.major > 0 && newest(major)) tags.push(String(version.major));
    if (latest) tags.push("latest");
  }
  if (newest(released)) tags.push("beta");
  return { latest, tags };
}

/** The versions among the repository's tags, with the commit each is on. */
export function releasedVersions(tags) {
  return tags.flatMap(({ name, commit }) =>
    name.startsWith("v") && VERSION.test(name.slice(1)) ? [{ ...parseVersion(name.slice(1)), commit }] : [],
  );
}

/** The version tags but `own`, as the publish job lists them. */
export function otherTags(tags, own) {
  const names = tags.map(({ name }) => name).filter((name) => name.startsWith("v") && name !== own);
  return names.sort().join(" ");
}

/** Why `version` can't be released from `branch` at `commit`. */
export function releaseErrors({ version, branch, commit, released }) {
  const errors = [];
  const line = `${version.major}.${version.minor}`;
  if (branch !== `release/${line}`) errors.push(`${version.text} is released from release/${line}, not ${branch}`);
  const same = released.find((other) => other.text === version.text);
  // The tag of an earlier try, or one pushed first, is on this commit.
  if (same && same.commit !== commit) errors.push(`v${version.text} is already a tag, on ${same.commit}`);
  for (const other of released)
    if (other.major === version.major && other.minor === version.minor && compareVersions(other, version) > 0)
      errors.push(`${version.text} comes before ${other.text}, which is already a tag`);
  return errors;
}

/** The environment that asks for the approval (docs/RELEASING.md#before-the-first-release). */
export const APPROVAL = "release";

/**
 * Why it isn't ready, from GitHub's answers about it and the branches it
 * takes (null when there's none). GitHub makes one a job names and doesn't
 * find, with no protection at all, so it's looked at first.
 */
export function approvalErrors(found, policies) {
  if (!found) return [`There is no environment named ${APPROVAL}`];
  const errors = [];
  // "Protected branches only" takes every branch while none is protected.
  const patterns = found.deployment_branch_policy?.custom_branch_policies ? (policies?.branch_policies ?? []) : [];
  if (!patterns.length || patterns.some((policy) => policy.type === "tag" || !policy.name.startsWith("release/")))
    errors.push(`The environment ${APPROVAL} takes other branches than release/*: limit it to those`);
  const reviewers = found.protection_rules?.find((rule) => rule.type === "required_reviewers")?.reviewers;
  if (!reviewers?.length) errors.push(`The environment ${APPROVAL} has no required reviewers`);
  return errors;
}

/** The workflows that must have passed on the commit a release is made from. */
export const CHECKS = ["server.yml", "web.yml", "repo.yml"];

/**
 * The newest run that tested the commit itself. A pull request's is listed
 * under its branch's commit, but ran on that merged with the base.
 */
export function newestRun(answer) {
  return answer?.workflow_runs.find((run) => run.event !== "pull_request");
}

/** `runs` is the newest run of each on the commit, if there is one. */
export function checkErrors(runs, branch) {
  return CHECKS.filter((file) => runs[file]?.conclusion !== "success").map((file) => {
    const said = runs[file] ? (runs[file].conclusion ?? runs[file].status) : "not run";
    return `${file} hasn't passed on this commit (${said}): gh workflow run ${file} --ref ${branch}`;
  });
}

/** What a dry run away from a release branch builds as: the next minor version's first beta. */
export function trialVersion(current) {
  const { major, minor } = parseVersion(current);
  return `${major}.${minor + 1}.0-beta.1`;
}

export const imageName = (repository) => `ghcr.io/${repository.toLowerCase()}`;

/** Every release's last words: the image, the API's document, and how to check a download. */
export function notesPage(notes, version, repository) {
  return `${notes}

---

The Docker image is \`${imageName(repository)}:${version}\`, for x86-64 and ARM64.

For writing an app, \`${apiDocument(version)}\` describes this version's API (OpenAPI).

To check a download, put \`SHA256SUMS\` in the same folder and run \`sha256sum --check --ignore-missing SHA256SUMS\` (on a Mac, \`shasum -a 256 --check --ignore-missing SHA256SUMS\`). To check that it was built from this repository, run \`gh attestation verify <file> --repo ${repository}\` with the GitHub CLI.
`;
}

// ---- The files -------------------------------------------------------------

/** The API's OpenAPI document, by its name in a release. */
const apiDocument = (version) => `bosh-${version}-openapi.json`;

/** Windows' archives join them once Windows is checked by hand (specs/practices.md#releases). */
export function releaseFiles(version) {
  return ["linux-arm64.tar.gz", "linux-x86_64-static.tar.gz", "linux-x86_64.tar.gz", "macos-arm64.tar.gz"]
    .concat("synology-x86_64.spk", "openapi.json")
    .map((end) => `bosh-${version}-${end}`);
}

/**
 * The checksum file, once `files` (name to SHA-256) are exactly the
 * release's and each is the one its build job said it made (`built`, lines
 * of `sha256sum`).
 */
export function checksums(version, files, built) {
  const said = new Map(
    built
      .split("\n")
      .filter((line) => line.trim())
      .map((line) => {
        const found = line.trim().match(/^([0-9a-f]{64}) [ *](\S+)$/);
        if (!found) throw Error(`This isn't a file's checksum: ${line}`);
        return [found[2], found[1]];
      }),
  );
  const errors = [];
  const expected = releaseFiles(version);
  for (const name of expected) {
    if (!files.has(name)) errors.push(`${name} wasn't built`);
    else if (!said.has(name)) errors.push(`${name}'s build job didn't say its checksum`);
    else if (files.get(name) !== said.get(name)) errors.push(`${name} isn't the file its build job made`);
  }
  for (const name of new Set([...files.keys(), ...said.keys()]))
    if (!expected.includes(name)) errors.push(`${name} isn't one of the release's files`);
  if (errors.length) throw Error(errors.join("\n"));
  return expected.map((name) => `${files.get(name)}  ${name}\n`).join("");
}

// ---- Commands --------------------------------------------------------------

const git = (...args) => execFileSync("git", args, { encoding: "utf8" });

// A page of a workflow's runs can pass the 1 MiB Node reads by default.
const options = { encoding: "utf8", maxBuffer: 32 * 1024 * 1024, stdio: ["ignore", "pipe", "pipe"] };

/** GitHub's answer, or null when it has none by that address. */
function github(path) {
  try {
    return JSON.parse(execFileSync("gh", ["api", path], options));
  } catch (error) {
    if (/HTTP 404/.test(error.stderr ?? "")) return null;
    throw Error(`GitHub didn't answer for ${path}: ${error.stderr || error.message}`);
  }
}

/** GitHub creates no tag for a workflow's token on a commit whose workflows aren't the default branch's. */
function workflowsDiffer(defaultBranch) {
  return git("diff", "--name-only", `origin/${defaultBranch}`, "HEAD", "--", ".github/workflows").trim() !== "";
}

function plan(root, env) {
  const publish = env.PUBLISH === "true";
  const branch = env.GITHUB_REF.replace(/^refs\/heads\//, "");
  const trial = !branch.startsWith("release/");
  if (publish && trial) throw Error(`Releases are made from a release branch, such as release/0.1, not ${branch}`);

  const current = currentVersion(root);
  const version = parseVersion(trial ? trialVersion(current) : current);
  const tags = git("for-each-ref", "refs/tags", "--format=%(refname:short) %(objectname) %(*objectname)");
  const tagged = tags
    .split("\n")
    .filter(Boolean)
    .map((line) => line.split(" "))
    .map(([name, object, commit]) => ({ name, commit: commit || object }));
  const released = releasedVersions(tagged);
  const errors = versionErrors(root);
  let notes = "";
  try {
    const changelog = read(root, CHANGELOG);
    // Just after a release, nothing is under Unreleased to try.
    const empty = trial && changelogSections(changelog)[0]?.body === "";
    notes = empty ? "- A dry run." : releaseNotes(changelog, version);
  } catch (error) {
    errors.push(error.message);
  }

  if (!trial) {
    errors.push(...releaseErrors({ version, branch, commit: env.GITHUB_SHA, released }));
    // What only publishing needs. A dry run says it too, and goes on.
    const repository = `repos/${env.GITHUB_REPOSITORY}`;
    const approval = `${repository}/environments/${APPROVAL}`;
    const found = github(approval);
    const setup = approvalErrors(found, found && github(`${approval}/deployment-branch-policies`));
    const newest = (file) =>
      newestRun(github(`${repository}/actions/workflows/${file}/runs?head_sha=${env.GITHUB_SHA}&per_page=100`));
    // GitHub answers for a published release here, never for a draft.
    if (github(`${repository}/releases/tags/v${version.text}`))
      setup.push(`${version.text} is already released. If its image has no tags, see docs/RELEASING.md#when-it-fails`);
    setup.push(...checkErrors(Object.fromEntries(CHECKS.map((file) => [file, newest(file)])), branch));
    if (!released.some((other) => other.text === version.text) && workflowsDiffer(env.DEFAULT_BRANCH))
      setup.push(
        `The workflows here aren't ${env.DEFAULT_BRANCH}'s, so GitHub won't let this one make the tag. ` +
          `Push it first: git tag v${version.text} ${env.GITHUB_SHA} && git push origin v${version.text}`,
      );
    if (publish) errors.push(...setup);
    else for (const problem of setup) console.log(`::warning::${problem}`);
  }
  if (errors.length) throw Error(errors.join("\n"));

  const as = publishedAs(
    version,
    released.filter((other) => other.text !== version.text),
  );
  const page = notesPage(notes, version.text, env.GITHUB_REPOSITORY);
  const outputs = {
    version: version.text,
    "trial-version": trial ? version.text : "",
    tag: `v${version.text}`,
    prerelease: Boolean(version.pre),
    latest: as.latest,
    image: imageName(env.GITHUB_REPOSITORY),
    "image-tags": as.tags.join(" "),
    // The publish job stops when there are others by then.
    "other-tags": otherTags(tagged, `v${version.text}`),
    // So the publish job knows the notes that were shown for approval.
    "notes-digest": createHash("sha256").update(page).digest("hex"),
  };
  const lines = Object.entries(outputs).map(([key, value]) => `${key}=${value}\n`);
  if (env.GITHUB_OUTPUT) appendFileSync(env.GITHUB_OUTPUT, lines.join(""));
  console.log(lines.join(""));
  writeFileSync(join(root, "notes.md"), page);
  writeFileSync(
    join(root, "summary.md"),
    `## Bosh ${version.text}${publish ? "" : " (dry run)"}\n\n` +
      `- Commit \`${env.GITHUB_SHA}\`, tag \`${outputs.tag}\`\n` +
      `- ${version.pre ? "A pre-release" : as.latest ? "The latest release" : "Not the latest release"}\n` +
      as.tags.map((tag) => `- \`${outputs.image}:${tag}\`\n`).join("") +
      releaseFiles(version.text)
        .map((name) => `- \`${name}\`\n`)
        .join("") +
      `\n### Notes\n\n${page}`,
  );
}

/**
 * No job builds the API's document: it's the committed one, which a test holds
 * to what the server serves, so its checksum is taken here. Setting its version
 * changes only a dry run's: `plan` stops a release whose document has another.
 * A document that came from a build job instead stops the release.
 */
export function files(root, folder, env) {
  const version = env.VERSION;
  const hash = (content) => createHash("sha256").update(content).digest("hex");
  const document = replaceIn(read(root, API), apiVersion, version, API);
  writeFileSync(join(folder, apiDocument(version)), document, { flag: "wx" });
  const found = new Map(readdirSync(folder).map((name) => [name, hash(readFileSync(join(folder, name)))]));
  const sums = checksums(version, found, `${hash(document)}  ${apiDocument(version)}\n${env.DIGESTS}`);
  writeFileSync(join(folder, "SHA256SUMS"), sums);
  console.log(sums);
}

function main([command, argument, ...rest]) {
  const root = fileURLToPath(new URL("..", import.meta.url));
  const today = new Date().toISOString().slice(0, 10);
  if (rest.length) throw Error(`I don't know what to do with ${rest.join(" ")}`);
  if (command === "set" && argument) setVersion(root, argument);
  else if (command === "prepare" && argument) prepare(root, argument, today);
  else if (command === "files" && argument) return files(root, argument, process.env);
  else if (command === "plan" && !argument) return plan(root, process.env);
  else if (command) throw Error("Usage: bun scripts/release.mjs [set <version> | prepare <version>]");
  const errors = versionErrors(root);
  if (errors.length) throw Error(errors.join("\n"));
  console.log(currentVersion(root));
}

// Run directly, through a link too.
if (existsSync(process.argv[1] ?? "") && import.meta.url === pathToFileURL(realpathSync(process.argv[1])).href) {
  try {
    main(process.argv.slice(2));
  } catch (error) {
    for (const line of error.message.split("\n")) console.log(process.env.GITHUB_ACTIONS ? `::error::${line}` : line);
    process.exitCode = 1;
  }
}
