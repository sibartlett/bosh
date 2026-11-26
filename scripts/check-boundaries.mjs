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
//    depends on neither API, which call it.
//
// Licenses are cargo deny's (deny.toml). Development dependencies don't
// count: tests may reach across.
//
//   bun scripts/check-boundaries.mjs     lists what it finds, and fails if anything
import { execFileSync } from "node:child_process";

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
  if (reaches(idOf("cast")).includes(api)) found.push(`cast depends on ${api}: the APIs call casting, not the other way`);
for (const dep of reaches(idOf("transcoder-api"))) found.push(`transcoder-api depends on ${dep}: it holds only the protocol's types`);

if (found.length) {
  console.error(found.join("\n"));
  process.exit(1);
}
console.log(`Boundaries: ${ours.size} crates, none crossed.`);
