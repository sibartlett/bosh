import { mkdir, mkdtemp, rename, rm } from "node:fs/promises";
import { tmpdir } from "node:os";
import { extname, resolve, sep } from "node:path";
import { fileURLToPath } from "node:url";
import { parseArgs } from "node:util";
import { chromium } from "playwright-core";
import { mediaIndex } from "../../demo/media-format";
import { offlineMark } from "../../web/src/offline/keep";
import { artworkFiles, channelLogo, installCaptureFixture, trainEpisodes } from "./fixture.mjs";

const help = `Usage: bun run screenshots [--features | --docs] [--url http://localhost:5174/demo/]

By default, captures demo/dist through a temporary loopback server.
Pass --features to refresh only the Features page images.
Pass --docs to refresh only guide images from the local demo build.
Pass --url to capture a running demo instead. Use bun run --cwd ../demo build to prepare local media.
Use bun run --cwd ../web build to prepare the offline client. Requires Chrome and cwebp on the machine.
Set BOSH_CHROME_PATH to use a different Chrome or Chromium executable.`;

const home = { path: "", title: "Home", artwork: "lowWater", subject: showFeaturedLogo };

const captures = [
  { ...home, name: "library", width: 1440, height: 960 },
  { ...home, name: "tv", width: 1440, height: 810, path: "?tv", focus: true },
  { ...home, name: "home-small", width: 390, height: 800 },
  {
    name: "downloads",
    width: 1024,
    height: 720,
    path: "downloads/other",
    title: "Downloads",
    artwork: "lastTrain",
    otherDevices: true,
    clip: { x: 211, y: 80, width: 713, height: 640 },
  },
  { name: "downloads-phone", width: 390, height: 600, path: "downloads", title: "Downloads", offline: true },
  { name: "guide", width: 1440, height: 850, path: "live", title: "Live TV" },
  { name: "guide-small", width: 390, height: 720, path: "live", title: "Live TV" },
  {
    name: "casting",
    width: 320,
    height: 480,
    clip: { x: 0, y: 150, width: 320, height: 330 },
    path: "works/caminandes",
    title: "The Last Train",
    artwork: "lastTrain",
    casting: true,
  },
  // Fit the featured film in the 1200 × 630 link preview.
  { ...home, name: "social", file: "social.jpg", width: 1520, height: 798, scale: 1200 / 1520 },
];

/** A view captured at desktop and phone sizes, the phone's named `-phone`. */
const pair = (view, desktop, phone) => [
  { ...view, ...desktop },
  { ...view, ...phone, name: `${view.name}-phone` },
];

const features = [
  {
    name: "features-sign-in",
    width: 480,
    height: 780,
    path: "sign-in",
    title: "Sign in to Bosh Demo",
    // Show a signed-out browser on the sample household’s tailnet.
    replies: {
      "/api/v1/me": { status: 401, body: { code: "unauthorized", message: "Sign in" } },
      "/api/v1/auth/sso": {
        body: {
          ways: [
            { provider: "demo", kind: "oidc", name: "Authentik", address: "https://bosh.example.com", here: true },
          ],
        },
      },
      "/api/v1/auth/tailscale/device": {
        body: { state: "linked", login: "alex@example.com", account: { profile: "demo-profile", name: "Alex" } },
      },
    },
    async subject(page) {
      await page.getByRole("link", { name: "Sign in with Authentik" }).waitFor();
      // The page puts focus on the first way in once it has them all.
      await page
        .getByRole("button", { name: /Continue as Alex/ })
        .and(page.locator(":focus"))
        .waitFor();
    },
  },
  ...pair(
    {
      name: "features-collection",
      path: "collections/demo-open-movies",
      title: "Open Movies",
      subject: sortCollection,
    },
    { width: 1120, height: 790, clip: { x: 205, y: 66, width: 895, height: 705 } },
    { width: 390, height: 720, clip: { x: 0, y: 54, width: 390, height: 605 } },
  ),
  ...pair(
    { name: "features-download", path: "works/tears-of-steel", title: "Tears of Steel", subject: showQueuedDownload },
    { width: 1120, height: 900, clip: { x: 216, y: 68, width: 880, height: 704 } },
    { width: 390, height: 760, clip: { x: 0, y: 62, width: 390, height: 698 } },
  ),
  ...pair(
    { name: "features-dvr", path: "live", title: "Live TV", subject: scheduleGuideRecording },
    { width: 1120, height: 720, clip: { x: 205, y: 65, width: 895, height: 635 } },
    { width: 390, height: 720, clip: { x: 0, y: 61, width: 390, height: 595 } },
  ),
  {
    name: "features-age",
    width: 800,
    height: 970,
    path: "settings/users/a/demo-account/demo-jamie/sees",
    title: "Maya",
    async subject(page) {
      await page.getByRole("radio", { name: "A birthday" }).waitFor({ state: "attached" });
      return page.getByRole("heading", { name: "Age limit", exact: true }).locator("xpath=ancestor::section[1]");
    },
  },
];

// Keep the examples in the household guides on the same sample profile.
const maya = { path: "account/profiles/demo-jamie", title: "Maya", width: 1440, height: 960, pad: true };

// Point out the detail named in each caption without moving the controls.
async function highlight(locator) {
  await locator.evaluate((element) => {
    element.style.outline = "3px solid #ffd267";
    element.style.outlineOffset = "3px";
    element.style.borderRadius = "5px";
  });
}

// Bosh’s own settings in the integration guides.
const settings = { width: 1000, height: 1200, light: true };

/** Bosh’s address part way through a change to `way`, its `address` typed. */
const addressGuide = (name, way, address) => ({
  ...settings,
  name,
  path: "settings/network/address",
  title: "Address",
  async subject(page) {
    const section = page.getByRole("region", { name: "Only at home" });
    await section.getByRole("radio", { name: way }).check();
    await section.getByRole("textbox", { name: "Bosh’s address" }).fill(address);
    return section;
  },
});

const guides = [
  addressGuide("tailscale", /^Tailscale(?! Funnel)/, "bosh.example.ts.net"),
  addressGuide("caddy-home", /^HTTPS at home only/, "bosh.home.arpa"),
  {
    ...settings,
    name: "authentik-group",
    path: "settings/users/sign-in",
    title: "Users",
    replies: {
      "/api/v1/sign-in/providers/oidc": {
        body: {
          stranded: [],
          provider: {
            id: "demo",
            kind: "oidc",
            name: "Authentik",
            enabled: true,
            issuer: "https://auth.example.com/application/o/bosh/",
            client_id: "bosh",
            has_secret: true,
            address: "https://bosh.example.com",
            redirect: "https://bosh.example.com/api/v1/auth/sso/callback",
            new_accounts: {
              who: "group",
              group: "bosh-viewers",
              starting: { libraries: null, age_limit: null, home: false },
            },
            admin_group: null,
            sign_out_there: false,
            state: { state: "working", at: "2026-12-07T19:20:00Z" },
            linked: 1,
            without_password: [],
            only_way_in_for: [],
          },
        },
      },
    },
    async subject(page) {
      const section = page.getByRole("region", { name: "New accounts" });
      await section.getByRole("radio", { name: /^People in a group/, checked: true }).waitFor();
      // The limits under it load after the rest.
      await section.getByRole("radio", { name: /^Every library/, checked: true }).waitFor();
      return section;
    },
  },
  {
    name: "now-playing",
    path: "activity",
    title: "Activity",
    width: 1152,
    height: 900,
    scale: 2,
    async subject(page) {
      const session = page.getByRole("listitem", { name: /Riley on Kitchen iPad/ });
      await highlight(session.getByRole("button", { name: "How it plays" }));
      return session;
    },
  },
  {
    name: "ready-download",
    path: "activity/downloads",
    title: "Activity",
    width: 390,
    height: 900,
    scale: 2,
    pad: true,
    async subject(page) {
      const movie = page.getByRole("listitem").filter({ hasText: "Sprite Fright" });
      await highlight(movie.getByText("Ready", { exact: true }));
      return movie;
    },
  },
  {
    name: "quiet-hours",
    path: "settings/server",
    title: "Server",
    pad: true,
    width: 390,
    height: 900,
    scale: 2,
    async subject(page) {
      const hours = page.getByRole("group", { name: "Quiet hours" });
      await highlight(hours.locator("label").filter({ hasText: "The four quietest hours" }));
      return hours;
    },
  },
  {
    name: "how-it-plays",
    path: "play/llama-drama",
    title: "Caminandes",
    // Keep the track comparison above the live playback counters.
    clip: { x: 692, y: 0, width: 460, height: 320 },
    width: 1152,
    height: 900,
    scale: 2,
    async subject(page) {
      await page.getByRole("button", { name: /^Settings:/ }).click();
      await page
        .getByRole("dialog", { name: "Settings" })
        .getByRole("button", { name: /How it plays/ })
        .click();
      const panel = page.getByRole("complementary", { name: "How it plays" });
      await highlight(panel.getByRole("row", { name: /Video.*Direct Play/ }));
    },
  },
  {
    ...maya,
    name: "check-title",
    async subject(page) {
      const search = page.getByRole("searchbox", { name: "Check a title" });
      await search.fill("Tears of Steel");
      const movie = page.getByRole("button", { name: /^Tears of Steel/ });
      await movie.click();
      await page.getByText("Hidden from Maya", { exact: true }).waitFor();
      await page.mouse.move(0, 0);
      return page.getByRole("search", { name: "Check a title" });
    },
  },
  {
    ...maya,
    path: maya.path + "/can-do",
    width: 390,
    name: "download-permissions",
    async subject(page) {
      const downloads = page.getByRole("region", { name: "Downloads" });
      await downloads.getByRole("checkbox", { name: /^iPad/, checked: true }).waitFor();
      return downloads.locator("fieldset");
    },
  },
].map((guide) => ({ ...guide, file: `${guide.name}.webp` }));

// Capture Home once the featured logo has replaced the text title.
async function showFeaturedLogo(page) {
  await page
    .getByRole("heading", { name: "Low Water", exact: true })
    .and(page.locator('[data-logo="shown"], [data-logo="crossfade"]'))
    .waitFor();
}

async function sortCollection(page) {
  await page.getByRole("combobox", { name: "Sort" }).selectOption("title");
  await page.locator('main a[href$="/works/agent-327"]').first().waitFor();
}

async function showQueuedDownload(page) {
  await page.getByText("Queued for iPad", { exact: true }).click();
  await page.getByText("Queued on the server · 1080p", { exact: true }).waitFor();
}

async function scheduleGuideRecording(page) {
  const dialog = page.getByRole("dialog");
  const record = dialog.getByRole("button", { name: "Record", exact: true });
  // Free the demo's only connection for the 8:30 PM recording on Dusk.
  await page.getByRole("gridcell", { name: /^Caminandes Marathon,.*Records tonight at 8:30 PM/ }).click();
  await dialog.getByRole("button", { name: "Skip this one" }).click();
  await record.waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });

  await page
    .getByRole("gridcell", { name: /^Blender Open Movies, 8:30 PM/ })
    .first()
    .click();
  await record.click();
  await dialog.getByRole("button", { name: "Recording options", exact: true }).waitFor();
  await page.keyboard.press("Escape");
  await dialog.waitFor({ state: "hidden" });
  await page.getByRole("gridcell", { name: /^Blender Open Movies,.*Records tonight at 8:30 PM/ }).waitFor();
}

const outputFile = ({ name, file }) => file ?? `preview-${name}.webp`;
for (const capture of captures) {
  if (!/\.(?:jpg|webp)$/.test(outputFile(capture))) throw new Error(`Unsupported capture file: ${outputFile(capture)}`);
}

async function serveCapture(useBuiltDemo, offline) {
  const demoRoot = fileURLToPath(new URL("../../demo/dist/", import.meta.url));
  const demoIndex = Bun.file(resolve(demoRoot, "index.html"));
  if (useBuiltDemo && !(await demoIndex.exists())) {
    throw new Error("demo/dist is missing. Run bun run --cwd ../demo build or pass --url.");
  }
  if (useBuiltDemo && !(await Bun.file(resolve(demoRoot, "media", mediaIndex)).exists())) {
    throw new Error("Demo media is missing. Run bun run --cwd ../demo build before capturing screenshots.");
  }
  const webRoot = fileURLToPath(new URL("../../web/dist/", import.meta.url));
  const webIndex = Bun.file(resolve(webRoot, "index.html"));
  let offlineHtml;
  let seed;
  if (offline) {
    if (!(await webIndex.exists())) throw new Error("web/dist is missing. Run bun run --cwd ../web build.");
    // This is the shell the service worker would serve after losing the server.
    offlineHtml = (await webIndex.text()).replace(/<html\b/i, `<html ${offlineMark}=""`);
    seed = await Bun.build({
      entrypoints: [fileURLToPath(new URL("./seed-downloads.ts", import.meta.url))],
      target: "browser",
      // Vite fills this in with the client's words. The seed only stores files, so it needs none.
      define: { "import.meta.glob": "Object" },
    });
    if (!seed.success) throw new Error("Could not build the offline screenshot fixture.");
  }

  return Bun.serve({
    hostname: "127.0.0.1",
    port: 0,
    async fetch(request) {
      const path = new URL(request.url).pathname;
      if (path === "/capture-setup")
        return new Response("<!doctype html><title>Capture setup</title>", {
          headers: { "Content-Type": "text/html" },
        });
      if (path === "/capture-setup.js" && seed)
        return new Response(seed.outputs[0], {
          headers: { "Content-Type": "text/javascript" },
        });
      if (path === "/downloads" && offlineHtml)
        return new Response(offlineHtml, { headers: { "Content-Type": "text/html" } });
      if (path.startsWith("/api/")) return new Response(null, { status: 503 });
      const inDemo = path.startsWith("/demo/");
      const root = inDemo ? demoRoot : webRoot;
      const filePath = resolve(root, decodeURIComponent(path.slice(inDemo ? "/demo/".length : 1)));
      if (filePath !== resolve(root)) {
        if (!filePath.startsWith(root.endsWith(sep) ? root : root + sep))
          return new Response("Not found", { status: 404 });
        const file = Bun.file(filePath);
        if (await file.exists()) return new Response(file);
      }
      return inDemo && useBuiltDemo && request.headers.get("accept")?.includes("text/html")
        ? new Response(demoIndex)
        : new Response("Not found", { status: 404 });
    },
  });
}

async function takeScreenshot(browser, capture, fixture, directory, encoder) {
  const { name, width, height, path, title, casting, otherDevices, offline, clip, light, replies } = capture;
  const base = offline ? fixture.origin : fixture.demo;
  const page = await browser.newPage({
    viewport: { width, height },
    deviceScaleFactor: capture.scale ?? (casting ? 2 : 1),
    isMobile: width < 500,
    hasTouch: width < 500,
    colorScheme: "dark",
    reducedMotion: "reduce",
    timezoneId: "UTC",
    userAgent: offline
      ? "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 Mobile/15E148"
      : undefined,
  });
  try {
    page.setDefaultTimeout(15_000);
    // Keep the guide and the demo's date-relative seed data stable across runs.
    await page.clock.setFixedTime(new Date("2026-12-07T19:25:00Z"));
    const artUrls = {};
    for (const [key, file] of Object.entries(fixture.artwork ?? {})) {
      const url = new URL(`capture-art/${key}${extname(file)}`, base);
      artUrls[key] = url.href;
      await page.route(
        (requested) => requested.origin === url.origin && requested.pathname === url.pathname,
        (route) => route.fulfill({ path: file }),
      );
    }
    if (path === "live" && fixture.artwork) {
      const logoPath = /^\/api\/v1\/live\/channels\/screenshot-channel-(\d+)\/logo$/;
      await page.route(
        (requested) => requested.origin === base.origin && logoPath.test(requested.pathname),
        (route) => {
          const match = logoPath.exec(new URL(route.request().url()).pathname);
          const svg = channelLogo(Number(match[1]));
          return svg ? route.fulfill({ contentType: "image/svg+xml", body: svg }) : route.fulfill({ status: 404 });
        },
      );
    }
    if (light) await page.addInitScript(() => localStorage.setItem("bosh-theme", "light"));
    if (replies) {
      // Answer these in place of the demo’s own sample responses, for a capture with no fixture of its own.
      await page.addInitScript((replies) => {
        window.boshCaptureTransport = (transport) => async (request, options) => {
          const reply = replies[new URL(request.url).pathname];
          return reply ? Response.json(reply.body, { status: reply.status }) : transport(request, options);
        };
      }, replies);
    } else if (offline) {
      await page.addInitScript(
        (usage) => {
          Object.defineProperty(navigator, "standalone", { value: true });
          // Keep the storage label independent of the capture machine's quota.
          navigator.storage.estimate = async () => ({ quota: 10_800_000_000, usage });
        },
        fixture.downloadSizes.reduce((total, bytes) => total + bytes, 0),
      );
      await page.goto(new URL("capture-setup", base).href);
      await page.evaluate(
        async ({ episodes, artwork }) => {
          const { seedDownloads } = await import("/capture-setup.js");
          await seedDownloads(episodes, artwork);
        },
        {
          episodes: trainEpisodes.map((episode, index) => ({ ...episode, bytes: fixture.downloadSizes[index] })),
          artwork: artUrls,
        },
      );
    } else if (fixture.artwork) {
      const options = {
        artwork: artUrls,
        episodes: trainEpisodes,
        downloadSizes: otherDevices ? fixture.downloadSizes : undefined,
      };
      await page.addInitScript({ content: `(${installCaptureFixture.toString()})(${JSON.stringify(options)})` });
    }
    await page.goto(new URL(path, base).href);
    await page.getByRole("heading", { name: title, exact: true }).first().waitFor();
    if (name === "tv") await page.locator(".resume-card:focus-visible").waitFor();
    if (casting) {
      await page.getByRole("button", { name: "Casting and remote control" }).click();
      await page.getByText("Den TV", { exact: true }).waitFor();
      await page.getByText("Living Room Apple TV", { exact: true }).waitFor();
    }

    // Without the demo's control, a phone's top bar has the product's spacing again.
    await page.addStyleTag({
      content: ".demo-tools { display: none !important; } header:has(.demo-tools) { gap: 0.75rem !important; }",
    });
    if (otherDevices) {
      await page.getByRole("link", { name: "Other devices", exact: true }).waitFor();
      await page.getByText("The Last Train · S1 E3", { exact: true }).waitFor();
      // A mouse shows a row's buttons on hover; show the one that cancels the queued download.
      await page.getByText("Tears of Steel", { exact: true }).hover();
      await page.getByRole("button", { name: /^Cancel Tears of Steel for / }).waitFor();
    }
    if (offline) {
      await page.getByText("The server can’t be reached.", { exact: true }).waitFor();
      for (const { show } of trainEpisodes) {
        const episode = page.getByRole("link", { name: new RegExp(`Play ${show.title} S1 E${show.number}`) });
        await episode.locator("img").waitFor();
      }
    }
    if (path === "live" && fixture.artwork) await page.getByText("Northline 6", { exact: true }).first().waitFor();
    const subject = capture.subject ? await capture.subject(page) : null;
    // Leave the focus ring out of every picture but the TV’s.
    if (!capture.focus) await page.evaluate(() => document.activeElement?.blur());
    // Leave room around the controls when the article rounds the image corners.
    if (subject && capture.pad) {
      await subject.evaluate((element) => {
        element.style.padding = "16px";
        element.style.marginInline = "-16px";
        // Keep the phone’s fixed navigation clear of the crop.
        if (innerWidth < 500) element.scrollIntoView({ block: "center", behavior: "instant" });
      });
    }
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
    if (subject) await subject.screenshot({ path: png, animations: "disabled" });
    else await page.screenshot({ path: png, animations: "disabled", clip });
    const encode = Bun.spawnSync([encoder, "-quiet", "-q", "89", png, "-o", webp], { stderr: "pipe" });
    if (!encode.success) throw new Error(encode.stderr.toString() || "cwebp failed");
    return webp;
  } catch (error) {
    throw new Error(`Could not capture ${name}: ${error.message}`, { cause: error });
  } finally {
    await page.close();
  }
}

async function main(args) {
  const { values } = parseArgs({
    args,
    options: {
      help: { type: "boolean" },
      features: { type: "boolean" },
      docs: { type: "boolean" },
      url: { type: "string" },
    },
  });
  if (values.help) {
    console.log(help);
    return;
  }
  if (values.docs && (values.features || values.url !== undefined))
    throw new Error("Use --docs on its own to capture the local sample household.");
  const selected = values.docs ? guides : values.features ? features : [...captures, ...features];
  const encoder = Bun.which("cwebp");
  if (!encoder) throw new Error("Install cwebp, then retry. Run bun run screenshots --help for usage.");

  const artwork =
    values.features || values.docs
      ? undefined
      : Object.fromEntries(
          Object.entries(artworkFiles).map(([key, path]) => [key, fileURLToPath(new URL(path, import.meta.url))]),
        );
  for (const file of Object.values(artwork ?? {})) {
    if (!(await Bun.file(file).exists())) throw new Error(`Missing screenshot artwork: ${file}`);
  }
  let server;
  let browser;
  // Use the output filesystem so completed files can be renamed into place.
  const assets = fileURLToPath(new URL(values.docs ? "../src/assets/docs/" : "../public/assets/", import.meta.url));
  await mkdir(assets, { recursive: true });
  const directory = await mkdtemp(resolve(assets, ".capture-"));
  try {
    server = await serveCapture(!values.url, !!artwork);
    const demo = new URL(values.url ?? "/demo/", server.url);
    if (!demo.pathname.endsWith("/")) demo.pathname += "/";
    const downloadSizes = await Promise.all(
      (artwork ? trainEpisodes : []).map(async ({ work }) => {
        const url = new URL(`media/${work}-720p.mp4`, demo);
        // Only its headers, for how big it is: the Downloads shots play nothing.
        const { ok, status, headers, body } = await fetch(url);
        await body?.cancel();
        if (!ok) throw new Error(`Could not load screenshot media at ${url}: ${status}`);
        const size = Number(headers.get("content-length"));
        if (!size || !headers.get("content-type")?.startsWith("video/")) throw new Error(`Expected a video at ${url}`);
        return size;
      }),
    );
    const fixture = { artwork, demo, downloadSizes, origin: server.url };
    const executablePath = process.env.BOSH_CHROME_PATH;
    browser = await chromium.launch(executablePath ? { executablePath } : { channel: "chrome" });

    const outputs = [];
    for (const capture of selected) {
      const output = await takeScreenshot(
        browser,
        capture,
        features.includes(capture) ? { ...fixture, artwork: undefined } : fixture,
        directory,
        encoder,
      );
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
