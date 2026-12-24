import { expect, test } from "bun:test";
import { createHash } from "node:crypto";
import { readdirSync, readFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";
import { currentDigest, DOCKERFILE, images, pinned, versions } from "./pin-images.mjs";

const repository = fileURLToPath(new URL("..", import.meta.url));
const dockerfile = readFileSync(join(repository, DOCKERFILE), "utf8");
const old = `sha256:${"0".repeat(64)}`;

const PINNED = /^[^\s@]+:[\w.-]+@sha256:[0-9a-f]{64}$/;

test("every image the Dockerfile builds from has a tag and a digest", () => {
  const found = images(dockerfile);
  expect(found).toHaveLength(5);
  for (const image of found) expect(image).toMatch(PINNED);
});

test("the Dockerfile's Rust and Bun are the repository's (if not, run bun scripts/pin-images.mjs)", () => {
  const found = images(dockerfile);
  for (const [name, version] of Object.entries(versions(repository)))
    expect(found.filter((image) => image.startsWith(`${name}:`))).toEqual([expect.stringContaining(`:${version}-`)]);
});

test("images are found wherever a Dockerfile can name one", () => {
  const text = [
    "# syntax=docker/dockerfile:1",
    "ARG TOOLS=example.org/tools:1",
    `FROM one:1@${old} AS one-amd64`,
    "FROM --platform=linux/arm64 two:2 AS one-arm64",
    "FROM ${TOOLS} AS tools",
    "COPY --from=tools /a /b",
    "COPY --from=four:4 /a /b",
    "RUN --mount=type=bind,from=five:5,target=/x true",
    "from six:6 as last ",
    "COPY --from=last /a /b",
    "FROM one-${TARGETARCH}",
  ].join("\n");
  expect(images(text)).toEqual([
    "docker/dockerfile:1",
    `one:1@${old}`,
    "two:2",
    "example.org/tools:1",
    "four:4",
    "five:5",
    "six:6",
  ]);
});

test("a published image's Debian packages are never a cached layer", () => {
  const { docker } = Bun.YAML.parse(
    readFileSync(join(repository, ".github/workflows/build-packages.yml"), "utf8"),
  ).jobs;
  const build = docker.steps.find(({ uses }) => uses?.startsWith("docker/build-push-action@"));
  const stage = build.with["no-cache-filters"].match(/'(\w+)' \|\| ''/)[1];
  expect(dockerfile.slice(dockerfile.lastIndexOf("\nFROM "))).toMatch(
    new RegExp(`^\nFROM \\S+ AS ${stage}\n[^]*apt-get install`),
  );
});

test("the images the workflows run and build in are pinned", () => {
  const folder = join(repository, ".github/workflows");
  const found = readdirSync(folder)
    .map((file) => Bun.YAML.parse(readFileSync(join(folder, file), "utf8")))
    .flatMap(({ jobs }) => Object.values(jobs))
    .flatMap(({ container, services = {}, steps = [] }) => [
      container?.image ?? container,
      ...Object.values(services).map(({ image }) => image),
      ...steps.map(({ uses }) => uses?.match(/^docker:\/\/(.*)/)?.[1]),
      // What builds an image. Unnamed, it's the newest BuildKit.
      ...steps
        .filter(({ uses }) => uses?.startsWith("docker/setup-buildx-action@"))
        .map((step) => step.with?.["driver-opts"]?.replace(/^image=/, "") ?? "BuildKit"),
    ])
    .filter(Boolean);
  expect(found.length).toBeGreaterThanOrEqual(4);
  for (const image of found) expect(image).toMatch(/@sha256:[0-9a-f]{64}$/);
});

/** A registry that wants a token, as Docker Hub does. */
function registry(architectures) {
  const body = JSON.stringify({
    manifests: architectures.map((architecture) => ({ platform: { os: "linux", architecture } })),
  });
  const asked = [];
  const request = async (url, { headers }) => {
    asked.push(url);
    if (url.startsWith("https://auth.example/")) return Response.json({ token: "t" });
    if (headers.authorization !== "Bearer t")
      return new Response("", {
        status: 401,
        headers: { "www-authenticate": 'Bearer realm="https://auth.example/token",service="registry"' },
      });
    return new Response(body);
  };
  return { request, asked, digest: `sha256:${createHash("sha256").update(body).digest("hex")}` };
}

test("every image moves to its tag's present digest, a new one gets one, and nothing else changes", async () => {
  const { request, asked, digest } = registry(["amd64", "arm64", "s390x"]);
  const text = (pin, rust) =>
    [
      `ARG DEBIAN=debian:trixie-slim${pin}`,
      "FROM ${DEBIAN} AS a",
      `FROM rust:${rust}-trixie${pin} AS b`,
      `COPY --from=ghcr.io/x/y:1${pin} /a /b`,
      "RUN --mount=type=bind,from=a,target=/x echo rust:1 a=b",
    ].join("\n");
  for (const pin of ["", `@${old}`])
    expect(await pinned(text(pin, "1.0.0"), { rust: "1.2.3" }, request)).toBe(text(`@${digest}`, "1.2.3"));
  const manifests = new Set(asked.filter((url) => url.includes("/manifests/")));
  expect([...manifests].sort()).toEqual([
    "https://ghcr.io/v2/x/y/manifests/1",
    "https://registry-1.docker.io/v2/library/debian/manifests/trixie-slim",
    "https://registry-1.docker.io/v2/library/rust/manifests/1.2.3-trixie",
  ]);
  await expect(pinned(`FROM debian@${old}`, {}, request)).rejects.toThrow("no tag");
  // The tag is looked up, but isn't in the file to be replaced.
  await expect(pinned("ARG V=1\nFROM rust:${V}-trixie", {}, request)).rejects.toThrow("isn't written out");
});

test("an image without both architectures, or that isn't there, is refused", async () => {
  await expect(currentDigest("oven/bun", "1", registry(["amd64"]).request)).rejects.toThrow("linux/arm64");
  const missing = async () => new Response("", { status: 404 });
  await expect(currentDigest("rust", "9", missing)).rejects.toThrow("answered 404 for rust:9");
  const { request } = registry([]);
  const busy = async (url, options) =>
    url.startsWith("https://auth.example/") ? new Response("busy", { status: 503 }) : request(url, options);
  await expect(currentDigest("rust", "9", busy)).rejects.toThrow("answered 503 when asked for a token for rust:9");
});
