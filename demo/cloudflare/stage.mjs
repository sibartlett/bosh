import { fileURLToPath } from "node:url";

// Keep the original staging command pointed at the new Astro site build.
const site = fileURLToPath(new URL("../../site/", import.meta.url));
const build = Bun.spawn(["bun", "run", "build"], {
  cwd: site,
  stdout: "inherit",
  stderr: "inherit",
});
process.exit(await build.exited);
