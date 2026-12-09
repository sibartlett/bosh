import { mkdtemp, rename, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { chromium } from "playwright-core";
import { artworkFiles, channelLogo, installCaptureFixture } from "./fixture.mjs";

const help = `Usage: bun run screenshots [--url http://localhost:5174/demo/]

By default, captures demo/dist through a temporary loopback server.
Pass --url to capture a running demo instead. Use bun run --cwd ../demo build to prepare local media. Requires Chrome and cwebp on the machine.
Set BOSH_CHROME_PATH to use a different Chrome or Chromium executable.`;

const captures = [
  { name: "library", width: 1440, height: 960, path: "", title: "Home", artwork: "lowWater" },
  { name: "home-small", width: 390, height: 720, path: "", title: "Home", artwork: "lowWater" },
  { name: "show", width: 1440, height: 910, path: "works/caminandes", title: "The Last Train", artwork: "lastTrain" },
  {
    name: "show-small",
    width: 390,
    height: 720,
    path: "works/caminandes",
    title: "The Last Train",
    artwork: "lastTrain",
  },
  { name: "guide", width: 1440, height: 850, path: "live", title: "Live TV" },
  { name: "guide-small", width: 390, height: 720, path: "live", title: "Live TV" },
  {
    name: "mobile",
    width: 390,
    height: 660,
    path: "works/caminandes",
    title: "The Last Train",
    artwork: "lastTrain",
    casting: true,
  },
  // Link previews on social sites and chat apps.
  { name: "social", file: "social.jpg", width: 1200, height: 630, path: "", title: "Home", artwork: "lowWater" },
];

const outputFile = ({ name, file }) => file ?? `preview-${name}.webp`;
for (const capture of captures) {
  if (!/\.(?:jpg|webp)$/.test(outputFile(capture))) throw new Error(`Unsupported capture file: ${outputFile(capture)}`);
}

async function serveBuiltDemo() {
  const root = fileURLToPath(new URL("../../demo/dist/", import.meta.url));
  const index = Bun.file(resolve(root, "index.html"));
  if (!(await index.exists())) throw new Error("demo/dist is missing. Run bun run --cwd ../demo build or pass --url.");
  return Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(request) {
      const path = new URL(request.url).pathname;
      if (!path.startsWith("/demo/")) return new Response("Not found", { status: 404 });
      const filePath = resolve(root, decodeURIComponent(path.slice("/demo/".length)));
      if (filePath !== resolve(root)) {
        if (!filePath.startsWith(root.endsWith(sep) ? root : root + sep))
          return new Response("Not found", { status: 404 });
        const file = Bun.file(filePath);
        if (await file.exists()) return new Response(file);
      }
      return request.headers.get("accept")?.includes("text/html")
        ? new Response(index)
        : new Response("Not found", { status: 404 });
    },
  });
}

async function takeScreenshot(browser, demo, capture, artwork, directory, encoder) {
  const { name, width, height, path, title, casting } = capture;
  const page = await browser.newPage({
    viewport: { width, height },
    deviceScaleFactor: 1,
    isMobile: width < 500,
    hasTouch: width < 500,
    colorScheme: "dark",
    reducedMotion: "reduce",
    timezoneId: "UTC",
  });
  try {
    page.setDefaultTimeout(15_000);
    // Keep the guide and the demo's date-relative seed data stable across runs.
    await page.clock.setFixedTime(new Date("2026-12-07T19:25:00Z"));
    const artUrls = {};
    for (const [key, file] of Object.entries(artwork)) {
      const url = new URL(`capture-art/${key}.webp`, demo);
      artUrls[key] = url.href;
      await page.route(
        (requested) => requested.origin === url.origin && requested.pathname === url.pathname,
        (route) => route.fulfill({ path: file, contentType: "image/webp" }),
      );
    }
    if (path === "live") {
      const logoPath = /^\/api\/v1\/live\/channels\/screenshot-channel-(\d+)\/logo$/;
      await page.route(
        (requested) => requested.origin === demo.origin && logoPath.test(requested.pathname),
        (route) => {
          const match = logoPath.exec(new URL(route.request().url()).pathname);
          const svg = channelLogo(Number(match[1]));
          return svg ? route.fulfill({ contentType: "image/svg+xml", body: svg }) : route.fulfill({ status: 404 });
        },
      );
    }
    await page.addInitScript({ content: `(${installCaptureFixture.toString()})(${JSON.stringify(artUrls)})` });
    await page.goto(new URL(path, demo).href);
    await page.getByRole("heading", { name: title, exact: true }).first().waitFor();
    if (casting) {
      await page.getByRole("button", { name: "Casting and remote control" }).click();
      await page.getByText("Den TV", { exact: true }).waitFor();
      await page.getByText("Living Room Apple TV", { exact: true }).waitFor();
    }

    await page.addStyleTag({ content: ".demo-tools { display: none !important; }" });
    if (path === "live") await page.getByText("Northline 6", { exact: true }).first().waitFor();
    if (capture.artwork) {
      await page.waitForFunction(
        (src) =>
          Array.from(document.images).some((image) => image.currentSrc.split("?")[0] === src && image.naturalWidth > 0),
        artUrls[capture.artwork],
      );
    }
    await page.evaluate(async () => {
      await document.fonts.ready;
      const visibleImages = Array.from(document.images).filter((image) => {
        const bounds = image.getBoundingClientRect();
        return (
          bounds.height > 0 &&
          bounds.top < innerHeight &&
          bounds.bottom > 0 &&
          bounds.left < innerWidth &&
          bounds.right > 0
        );
      });
      for (const image of visibleImages) image.loading = "eager";
      await Promise.race([
        Promise.all(visibleImages.map((image) => image.decode())),
        new Promise((_, reject) => setTimeout(() => reject(new Error("Visible artwork did not load")), 10_000)),
      ]);
    });

    if (outputFile(capture).endsWith(".jpg")) {
      const jpeg = resolve(directory, capture.file);
      await page.screenshot({ path: jpeg, type: "jpeg", quality: 85, animations: "disabled" });
      return jpeg;
    }
    const png = resolve(directory, `${name}.png`);
    const webp = resolve(directory, outputFile(capture));
    await page.screenshot({ path: png, animations: "disabled" });
    const encode = Bun.spawnSync([encoder, "-quiet", "-q", "89", png, "-o", webp], { stderr: "pipe" });
    if (!encode.success) throw new Error(encode.stderr.toString() || "cwebp failed");
    return webp;
  } catch (error) {
    throw new Error(`Could not capture ${name}: ${error.message}`, { cause: error });
  } finally {
    await page.close();
  }
}

async function main([option, value, ...extra]) {
  if (option === "--help") {
    console.log(help);
    return;
  }
  if (option && (option !== "--url" || !value || extra.length)) throw new Error(help);
  const encoder = Bun.which("cwebp");
  if (!encoder) throw new Error("Install cwebp, then retry. Run bun run screenshots --help for usage.");

  const artwork = Object.fromEntries(
    Object.entries(artworkFiles).map(([key, path]) => [key, fileURLToPath(new URL(path, import.meta.url))]),
  );
  for (const file of Object.values(artwork)) {
    if (!(await Bun.file(file).exists())) throw new Error(`Missing screenshot artwork: ${file}`);
  }
  let server;
  let browser;
  // Use the output filesystem so completed files can be renamed into place.
  const assets = fileURLToPath(new URL("../public/assets/", import.meta.url));
  const directory = await mkdtemp(resolve(assets, ".capture-"));
  try {
    if (!value) server = await serveBuiltDemo();
    const demo = new URL(value ?? "/demo/", server?.url);
    if (!demo.pathname.endsWith("/")) demo.pathname += "/";
    const executablePath = process.env.BOSH_CHROME_PATH;
    browser = await chromium.launch(executablePath ? { executablePath } : { channel: "chrome" });

    const outputs = [];
    for (const capture of captures) {
      const output = await takeScreenshot(browser, demo, capture, artwork, directory, encoder);
      outputs.push([outputFile(capture), output]);
    }
    // Keep the existing set intact if any view fails to capture.
    for (const [file, output] of outputs) {
      await rename(output, resolve(assets, file));
      console.log(`Captured ${file}`);
    }
  } finally {
    await browser?.close();
    server?.stop(true);
    await rm(directory, { recursive: true, force: true });
  }
}

await main(process.argv.slice(2));
