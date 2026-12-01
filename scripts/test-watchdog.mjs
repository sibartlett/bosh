#!/usr/bin/env node
// Adapted from Pley's scripts/test-watchdog.ps1
// (https://github.com/pley-media-server/pley), Copyright (c) 2026 the Pley
// authors, AGPL-3.0-only; changed to run on every platform Bosh's CI does,
// running each test program itself rather than watching cargo's, so it
// names the tests that hadn't finished rather than printing stacks.
//
// Runs the workspace's tests as `cargo test` does, but ends any test
// program that runs longer than --minutes and names the tests in it that
// hadn't finished (Pley's scripts/test-watchdog.ps1, made for every
// platform CI runs on). Without it, a test that never finishes keeps CI's
// job until its time limit, and the log ends at "running N tests" without
// saying which.
//
//   node scripts/test-watchdog.mjs [--minutes 5] [cargo test args…] [-- test args…]
//
// cargo builds the test programs (`cargo test --no-run`), and this runs
// each in turn from its package's folder, as cargo does, reading what
// libtest says of each test as it ends; then the doc tests, under the same
// limit. A program over the limit is ended with whatever it started, and
// the run carries on with the next. The exit code is 1 when anything
// failed or was ended.
import { spawn, spawnSync } from "node:child_process";
import { dirname } from "node:path";
import { createInterface } from "node:readline";

const args = process.argv.slice(2);
let minutes = 5;
const at = args.indexOf("--minutes");
if (at >= 0) {
  minutes = Number(args[at + 1]);
  args.splice(at, 2);
  if (!(minutes > 0)) throw new Error("--minutes takes a number of minutes above 0");
}
const split = args.indexOf("--");
const cargoArgs = split >= 0 ? args.slice(0, split) : args;
const testArgs = split >= 0 ? args.slice(split + 1) : [];
const limitMs = minutes * 60_000;
const windows = process.platform === "win32";

/** Ends `child` and everything it started. */
function end(child) {
  if (windows) spawnSync("taskkill", ["/PID", String(child.pid), "/T", "/F"], { stdio: "ignore" });
  else {
    try {
      // Its own process group (spawned detached): the tests' children go with it.
      process.kill(-child.pid, "SIGKILL");
    } catch {
      child.kill("SIGKILL");
    }
  }
}

const running = new Set();
for (const signal of ["SIGINT", "SIGTERM"]) {
  process.on(signal, () => {
    for (const child of running) end(child);
    process.exit(130);
  });
}

/**
 * Runs `command`, its output passed on line by line to `line` and, unless
 * `quiet`, printed; ended with all it started after the limit. Resolves to
 * its exit code, or "timeout".
 */
function run(command, commandArgs, options, line = () => {}, quiet = false) {
  return new Promise((resolve, reject) => {
    const child = spawn(command, commandArgs, { ...options, stdio: ["ignore", "pipe", "inherit"], detached: !windows });
    running.add(child);
    let timedOut = false;
    const timer = setTimeout(() => {
      timedOut = true;
      end(child);
    }, limitMs);
    createInterface({ input: child.stdout }).on("line", (text) => {
      if (!quiet) console.log(text);
      line(text);
    });
    child.on("error", (error) => {
      clearTimeout(timer);
      running.delete(child);
      reject(error);
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      running.delete(child);
      resolve(timedOut ? "timeout" : (code ?? 1));
    });
  });
}

// ---- The test programs, as cargo builds them ----
const built = spawnSync("cargo", ["test", "--no-run", "--message-format=json-render-diagnostics", ...cargoArgs], {
  stdio: ["ignore", "pipe", "inherit"],
  encoding: "utf8",
  maxBuffer: 1 << 30,
});
// cargo said why on stderr; nothing waits to be written to stdout yet.
if (built.status !== 0) process.exit(built.status ?? 1);
const programs = [];
for (const text of built.stdout.split("\n")) {
  if (!text.startsWith("{")) continue;
  const message = JSON.parse(text);
  if (message.reason !== "compiler-artifact" || !message.executable || !message.profile?.test) continue;
  programs.push({
    executable: message.executable,
    manifest: message.manifest_path,
    name: `${message.target.name} (${message.target.kind.join(", ")})`,
  });
}
console.log(`Running ${programs.length} test programs; any that runs for over ${minutes} minutes is ended.`);

const failed = [];
for (const program of programs) {
  const cwd = dirname(program.manifest);
  const env = { ...process.env, CARGO_MANIFEST_DIR: cwd };
  // What it holds, so what didn't finish can be named.
  // Under the limit too: a program can hang before it lists anything.
  const tests = new Set();
  const listed = await run(
    program.executable,
    ["--list", "--format", "terse", ...testArgs],
    { cwd, env },
    (text) => text.endsWith(": test") && tests.add(text.slice(0, -": test".length)),
    true,
  );
  if (listed === "timeout") {
    console.log(`::error::${program.name} didn't list its tests within ${minutes} minutes and was ended.`);
    failed.push(`${program.name}: ended after ${minutes} minutes, listing its tests`);
    continue;
  }
  if (listed !== 0) console.log(`(${program.name} didn't list its tests: exit ${listed})`);
  console.log(`\n     Running ${program.name}: ${program.executable}`);
  const started = Date.now();
  const code = await run(program.executable, testArgs, { cwd, env }, (text) => {
    // "test name ... ok", or "test name - should panic ... ok".
    const done = /^test (.+?)(?: - should panic)? \.\.\. (ok|FAILED|ignored)/.exec(text);
    if (done) tests.delete(done[1]);
  });
  const took = Math.round((Date.now() - started) / 1000);
  if (code === "timeout") {
    const stuck = [...tests];
    console.log(
      `::error::${program.name} ran for over ${minutes} minutes and was ended. Not finished: ${stuck.join(", ") || "(none named)"}`,
    );
    failed.push(`${program.name}: ended after ${minutes} minutes (${stuck.length} unfinished: ${stuck.join(", ")})`);
  } else if (code !== 0) {
    failed.push(`${program.name}: failed (exit ${code})`);
  } else {
    console.log(`(${program.name} took ${took} s)`);
  }
}

// ---- The doc tests, unless targets were picked (cargo runs none then) ----
const TARGETS = [
  "--lib",
  "--bins",
  "--bin",
  "--tests",
  "--test",
  "--examples",
  "--example",
  "--benches",
  "--bench",
  "--all-targets",
];
if (!cargoArgs.some((a) => TARGETS.includes(a.split("=")[0]))) {
  console.log("\n   Doc-tests");
  const doc = await run("cargo", ["test", "--doc", ...cargoArgs, "--", ...testArgs], {});
  if (doc === "timeout") {
    console.log(`::error::The doc tests ran for over ${minutes} minutes and were ended.`);
    failed.push(`doc tests: ended after ${minutes} minutes`);
  } else if (doc !== 0) failed.push(`doc tests: failed (exit ${doc})`);
}

if (failed.length) {
  console.log(`\n${failed.length} failed:\n${failed.map((f) => `  ${f}`).join("\n")}`);
  // Left to end on its own, so the summary isn't cut off.
  process.exitCode = 1;
} else console.log("\nEvery test program passed.");
