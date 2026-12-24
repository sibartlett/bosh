// Moves the Docker image's base images on (docs/RELEASING.md#making-a-release).
// It asks the registries itself, so it needs no Docker.
//
//   bun scripts/pin-images.mjs
//
// The Dockerfile names each image by its tag and by the digest the tag had.
// This looks up what each tag is now and writes that, with Rust's and Bun's
// tags at the versions rust-toolchain.toml and package.json name.
import { createHash } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";
import { join } from "node:path";
import { fileURLToPath } from "node:url";

export const DOCKERFILE = "deploy/docker/Dockerfile";
// What the image is built for (.github/workflows/build-packages.yml).
const ARCHITECTURES = ["amd64", "arm64"];

/** Every image a Dockerfile builds from, as it's written there, but for its own stages. */
export function images(dockerfile) {
  const stages = [...dockerfile.matchAll(/^FROM .* AS (\S+)\s*$/gim)].map((found) => found[1]);
  const values = Object.fromEntries([...dockerfile.matchAll(/^ARG (\w+)=(\S+)\s*$/gim)].map((found) => found.slice(1)));
  // Each platform's stage is written out, so one stands for both.
  values.TARGETARCH = ARCHITECTURES[0];
  const names = [...dockerfile.matchAll(/^# syntax=(\S+)|^FROM (?:--\S+ )*(\S+)|\bfrom=([^\s,]+)/gim)]
    .map((found) => found[1] ?? found[2] ?? found[3])
    .map((name) => name.replace(/\$\{(\w+)\}/g, (whole, arg) => values[arg] ?? whole));
  return [...new Set(names)].filter((name) => !stages.includes(name));
}

/** The versions the repository names of what the image is built with. */
export function versions(root) {
  return {
    rust: readFileSync(join(root, "rust-toolchain.toml"), "utf8").match(/^channel = "(.*)"$/m)[1],
    "oven/bun": JSON.parse(readFileSync(join(root, "package.json"), "utf8")).packageManager.replace("bun@", ""),
  };
}

/** Asks for a public image's manifest, with the token a registry hands anyone. */
async function manifest(name, tag, request) {
  const parts = name.split("/");
  const elsewhere = parts.length > 1 && parts[0].includes(".");
  const registry = elsewhere ? parts.shift() : "registry-1.docker.io";
  if (!elsewhere && parts.length === 1) parts.unshift("library");
  const repository = parts.join("/");
  const accept = "application/vnd.oci.image.index.v1+json, application/vnd.docker.distribution.manifest.list.v2+json";
  const get = async (url, headers) => request(url, { headers, signal: AbortSignal.timeout(30_000) });
  const url = `https://${registry}/v2/${repository}/manifests/${tag}`;
  let answer = await get(url, { accept });
  if (answer.status === 401) {
    const asks = answer.headers.get("www-authenticate") ?? "";
    const { realm, service } = Object.fromEntries(
      [...asks.matchAll(/(\w+)="([^"]*)"/g)].map((found) => found.slice(1)),
    );
    if (!realm) throw Error(`${registry} doesn't say where to get a token`);
    const query = new URLSearchParams({ service, scope: `repository:${repository}:pull` });
    const signed = await get(`${realm}?${query}`, {});
    if (!signed.ok) throw Error(`${registry} answered ${signed.status} when asked for a token for ${name}:${tag}`);
    const { token } = await signed.json();
    answer = await get(url, { accept, authorization: `Bearer ${token}` });
  }
  if (!answer.ok) throw Error(`${registry} answered ${answer.status} for ${name}:${tag}`);
  return Buffer.from(await answer.arrayBuffer());
}

/** The digest of what a tag is now: of the index of all its platforms, never of one platform's image. */
export async function currentDigest(name, tag, request = fetch) {
  const body = await manifest(name, tag, request);
  const platforms = (JSON.parse(body).manifests ?? []).map(
    ({ platform }) => `${platform?.os}/${platform?.architecture}`,
  );
  for (const arch of ARCHITECTURES)
    if (!platforms.includes(`linux/${arch}`)) throw Error(`${name}:${tag} has no image for linux/${arch}`);
  return `sha256:${createHash("sha256").update(body).digest("hex")}`;
}

/** The Dockerfile with every image at what its tag is now. */
export async function pinned(dockerfile, wanted, request = fetch) {
  const moved = await Promise.all(
    images(dockerfile).map(async (image) => {
      const [, name, old] = image.match(/^([^@]+):([\w.-]+)(?:@|$)/) ?? [];
      if (!name) throw Error(`${image} has no tag to look up`);
      const tag = name in wanted ? old.replace(/^[\d.]+/, wanted[name]) : old;
      return [image, `${name}:${tag}@${await currentDigest(name, tag, request)}`];
    }),
  );
  const now = new Map(moved);
  const text = dockerfile.replace(/[^\s=,]+/g, (word) => now.get(word) ?? word);
  const written = images(text);
  for (const [image, pin] of moved)
    if (!written.includes(pin)) throw Error(`${image} isn't written out in the Dockerfile, so it can't be moved`);
  return text;
}

if (import.meta.main) {
  const root = fileURLToPath(new URL("..", import.meta.url));
  const file = join(root, DOCKERFILE);
  const before = readFileSync(file, "utf8");
  const after = await pinned(before, versions(root));
  const moved = images(after).filter((image) => !images(before).includes(image));
  if (moved.length) writeFileSync(file, after);
  console.log(moved.length ? `Moved in ${DOCKERFILE}:\n${moved.join("\n")}` : "Every base image is its tag's newest.");
}
