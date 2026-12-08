import { createElement } from "react";
import { setApiTransport } from "../web/src/api";
import { mount } from "../web/src/mount";
import icon from "../web/src/brand/icon.svg";
import { chooseTarget } from "../web/src/remote/socket";
import { startDevices } from "./cast-controls";
import { buttonClass } from "../web/src/ui";
import { createTransport } from "./transport";
import films from "./media.json";
import artwork from "./artwork.json";
import { mediaIndex } from "./media-format";
import { startLive } from "./live";
import { reset } from "./state";
import { DemoTools } from "./DemoTools";
import "./demo.css";

document.querySelector<HTMLLinkElement>('link[rel="icon"]')!.href = icon;

const credits = document.querySelector<HTMLDialogElement>("#credits")!;
const list = document.querySelector("#credits-list")!;
for (const film of [...films, ...artwork]) {
  const item = document.createElement("li");
  const source = document.createElement("a");
  source.href = film.source;
  source.textContent = film.title;
  const license = document.createElement("a");
  license.href = film.licenseUrl;
  license.textContent = film.license;
  item.append(source, ` by ${film.credit}. `, license);
  list.append(item);
}

credits.querySelector("button")!.className = buttonClass("quiet");
function restartDemo() {
  reset();
  chooseTarget(null);
  location.replace(import.meta.env.BASE_URL);
}

const root = document.querySelector<HTMLElement>("#root")!;
try {
  const response = await fetch(`${import.meta.env.BASE_URL}media/${mediaIndex}`);
  if (!response.ok) throw new Error("Media index unavailable");
  const assets = await response.json();
  const casting = startDevices(assets);
  const transport = createTransport(assets, startLive(), casting);
  // The isolated screenshot capture browser can replace sample API responses.
  const capture = (
    globalThis as typeof globalThis & {
      boshCaptureTransport?: (transport: typeof fetch) => typeof fetch;
    }
  ).boshCaptureTransport;
  setApiTransport(capture?.(transport) ?? transport);
  mount(
    root,
    import.meta.env.BASE_URL,
    createElement(DemoTools, {
      showCredits: () => credits.showModal(),
      restart: restartDemo,
    }),
  );
} catch {
  root.className = "p-6";
  root.textContent = "Demo media is unavailable. See demo/README.md for setup.";
}
