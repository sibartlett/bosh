import { createElement } from "react";
import { setApiTransport } from "../web/src/api";
import { mount } from "../web/src/mount";
import { dropLook } from "../web/src/shell/look";
import { chooseTarget } from "../web/src/remote/socket";
import { startDevices } from "./cast-controls";
import { demoUrl, mediaUrl } from "./catalog";
import { createTransport } from "./transport";
import { mediaIndex } from "./media-format";
import { startLive } from "./live";
import { lineup } from "./schedule";
import { reset } from "./state";
import { DemoTools } from "./DemoTools";
import "./demo.css";

function restartDemo() {
  reset();
  chooseTarget(null);
  // The sample household's looks are Bosh's own: none is drawn before the page.
  dropLook();
  location.replace(import.meta.env.BASE_URL);
}

const root = document.querySelector<HTMLElement>("#root")!;
const demoChannels = new Set(lineup.map(({ id }) => id));
// The live channel's worker registers while the media index loads.
const liveReady = startLive();
try {
  const response = await fetch(mediaUrl(mediaIndex));
  if (!response.ok) throw new Error("Media index unavailable");
  const assets = await response.json();
  const casting = startDevices(assets);
  const transport = createTransport(assets, liveReady, casting);
  // The isolated screenshot capture browser can replace sample API responses.
  const capture = (
    globalThis as typeof globalThis & {
      boshCaptureTransport?: (transport: typeof fetch) => typeof fetch;
    }
  ).boshCaptureTransport;
  setApiTransport(capture?.(transport) ?? transport);
  mount(root, {
    basename: import.meta.env.BASE_URL,
    headerActions: createElement(DemoTools, { restart: restartDemo, moving: transport.moving }),
    channelLogoUrl: (id) => (demoChannels.has(id) ? demoUrl(`channel-logos/${id}.svg`) : undefined),
    // The demo's own state is the record; screens kept from before a reset would be stale.
    keepScreens: false,
  });
} catch {
  root.className = "p-6";
  root.textContent = "Demo media is unavailable. See demo/README.md for setup.";
}
