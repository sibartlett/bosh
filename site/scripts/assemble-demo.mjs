import { cp, mkdir, readdir } from "node:fs/promises";

const source = new URL("../../demo/dist/", import.meta.url);
const destination = new URL("../dist/demo/", import.meta.url);
await mkdir(destination, { recursive: true });

for (const { name } of await readdir(source, { withFileTypes: true })) {
  // Media is uploaded independently to R2. Cloudflare serves compression.
  if (name === "media" || /\.(br|gz)$/.test(name)) continue;
  await cp(new URL(name, source), new URL(name, destination), {
    recursive: true,
    filter: (path) => !/\.(br|gz)$/.test(path),
  });
}
