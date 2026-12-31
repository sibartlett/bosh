#!/usr/bin/env bun
// The boundaries between Bosh's crates that CI checks
// (specs/overview.md#boundaries), from Cargo's resolved dependency graph:
//
//  - the transcoder is a separate program, spoken to only over HTTP: no
//    other crate depends on it, directly or through another crate;
//  - `transcoder-api` holds the protocol's types and neither side's code:
//    it depends on no crate of ours;
//  - `jellyfin`, the Jellyfin-compatible API, sits beside the server's own
//    API and never depends on it: both are made of the same parts;
//  - `cast`, casting to the network's devices, is one of those parts: it
//    depends on neither API, which call it;
//  - `scan` and `backups` copy the workspace's lints rather than taking
//    them, so scan's test build's counting allocator, and backups' Windows
//    access lists, may use `unsafe`: each copy is the workspace's, but for
//    `unsafe_code` denied rather than forbidden. So do `disks`, for
//    Windows' volumes' disks, and `live-api`, whose tests use scan's
//    allocator.
//
// Licenses are cargo deny's (deny.toml). Development dependencies don't
// count: tests may reach across.
//
//   bun scripts/check-boundaries.mjs     lists what it finds, and fails if anything
import { execFileSync } from "node:child_process";
import { readFileSync } from "node:fs";

const meta = JSON.parse(
  execFileSync("cargo", ["metadata", "--format-version", "1", "--locked"], {
    encoding: "utf8",
    maxBuffer: 64 * 1024 * 1024,
  }),
);
const ours = new Map(meta.packages.filter((p) => meta.workspace_members.includes(p.id)).map((p) => [p.id, p.name]));
const nodes = new Map(meta.resolve.nodes.map((n) => [n.id, n]));
const idOf = (name) => [...ours].find(([, n]) => n === name)?.[0];

// A renamed crate would otherwise turn its check off without a word.
const missing = ["transcoder", "transcoder-api", "jellyfin", "api", "cast"].filter((name) => !idOf(name));
if (missing.length) {
  console.error(`Not in the workspace: ${missing.join(", ")}. Update scripts/check-boundaries.mjs.`);
  process.exit(1);
}

/** Our crates that `id` depends on at run or build time, directly or not. */
function reaches(id) {
  const seen = new Set();
  const todo = [id];
  while (todo.length) {
    for (const dep of nodes.get(todo.pop())?.deps ?? []) {
      const runtime = dep.dep_kinds.some((k) => k.kind !== "dev");
      if (runtime && !seen.has(dep.pkg)) {
        seen.add(dep.pkg);
        todo.push(dep.pkg);
      }
    }
  }
  return [...seen].filter((d) => ours.has(d)).map((d) => ours.get(d));
}

const found = [];
for (const [id, name] of ours) {
  if (name !== "transcoder" && reaches(id).includes("transcoder"))
    found.push(`${name} depends on transcoder: the server speaks to it only over HTTP`);
}
if (reaches(idOf("jellyfin")).includes("api"))
  found.push("jellyfin depends on api: the Jellyfin-compatible API sits beside the server's own");
for (const api of ["api", "jellyfin"])
  if (reaches(idOf("cast")).includes(api))
    found.push(`cast depends on ${api}: the APIs call casting, not the other way`);
for (const dep of reaches(idOf("transcoder-api")))
  found.push(`transcoder-api depends on ${dep}: it holds only the protocol's types`);

/** A TOML line without its comment: a `#` outside quoted strings. */
function uncommented(line) {
  let quote = null;
  for (let i = 0; i < line.length; i++) {
    const c = line[i];
    if (quote === '"' && c === "\\") i++;
    else if (quote && c === quote) quote = null;
    else if (!quote && (c === '"' || c === "'")) quote = c;
    else if (!quote && c === "#") return line.slice(0, i);
  }
  return line;
}

/** The lints in a Cargo.toml's tables named `prefix.<tool>`, as `tool.lint = level`. */
function lints(path, prefix) {
  const read = new Map();
  let tool = null;
  // Under `[prefix]` itself, a lint is named with its tool: `clippy.x = …`.
  let dotted = false;
  // An inline table may run over several lines (TOML 1.1): its lines are
  // read as one, from its `{` to the `}` that closes it.
  let open = "";
  for (const raw of readFileSync(new URL(`../${path}`, import.meta.url), "utf8").split("\n")) {
    let line = uncommented(raw).trim();
    if (open) {
      line = `${open} ${line}`;
      open = "";
    }
    // Braces in quoted strings don't count.
    const bare = line.replace(/"(?:[^"\\]|\\.)*"|'[^']*'/g, '""');
    const depth = (bare.match(/\{/g) ?? []).length - (bare.match(/\}/g) ?? []).length;
    if (depth > 0) {
      open = line;
      continue;
    }
    if (line.startsWith("[")) {
      // An array of tables (`[[bin]]`) is no lints' table.
      const table = line.match(/^\[([^\[\]]+)\]$/);
      const name = table?.[1].trim();
      tool = name?.startsWith(`${prefix}.`) ? name.slice(prefix.length + 1) : null;
      dotted = name === prefix;
      continue;
    }
    // `lint = "level"`, or `lint = { level = "level", priority = n }`
    // (a trailing comma allowed, as TOML 1.1 does).
    const lint = line.match(/^([\w.-]+)\s*=\s*(?:"(\w+)"|\{(.*)\})$/);
    if (!lint || !(tool || dotted)) continue;
    const key = dotted ? lint[1] : `${tool}.${lint[1]}`;
    if (!/^[\w-]+\.[\w-]+$/.test(key)) continue;
    const level = lint[2] ?? lint[3].match(/level\s*=\s*"(\w+)"/)?.[1] ?? "unreadable";
    const priority = Number(lint[3]?.match(/priority\s*=\s*(-?\d+)/)?.[1] ?? 0);
    read.set(key, { level, priority });
  }
  // An inline table never closed would have hidden every line after it.
  if (open)
    found.push(
      `${path}: an inline table isn't closed, which hides the lines after it: update scripts/check-boundaries.mjs if it's valid TOML`,
    );
  return read;
}

const workspaceLints = lints("Cargo.toml", "workspace.lints");
const copyShould = new Map(workspaceLints);
const unsafe = copyShould.get("rust.unsafe_code");
if (unsafe?.level === "forbid") copyShould.set("rust.unsafe_code", { ...unsafe, level: "deny" });
const shown = (lint) => (lint ? `${lint.level}${lint.priority ? ` (priority ${lint.priority})` : ""}` : "missing");
if (!workspaceLints.size)
  found.push("the workspace's lints weren't found in Cargo.toml: update scripts/check-boundaries.mjs");
for (const crate of ["scan", "live-api", "backups", "disks"]) {
  const copied = lints(`crates/${crate}/Cargo.toml`, "lints");
  for (const [lint, should] of copyShould) {
    const is = copied.get(lint);
    if (is?.level !== should.level || is?.priority !== should.priority)
      found.push(
        `${crate}: ${lint} is ${shown(is)}, not ${shown(should)}: keep crates/${crate}/Cargo.toml's lints the workspace's`,
      );
  }
  for (const lint of copied.keys())
    if (!copyShould.has(lint))
      found.push(`${crate}: has ${lint}, which the workspace's lints don't: keep them the same`);
}

if (found.length) {
  console.error(found.join("\n"));
  process.exit(1);
}
console.log(`Boundaries: ${ours.size} crates, none crossed.`);
