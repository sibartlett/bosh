import { mount } from "./mount";
import { openedOffline, registerWorker } from "./offline/register";

const root = document.getElementById("root");
if (root) {
  // Opened by the service worker because Bosh couldn't be had: offline.
  mount(root, { offline: openedOffline() });
}
// The built client only: the development server has no worker to give. Once
// the page has loaded, so keeping the build doesn't slow the first opening.
if (import.meta.env.PROD) window.addEventListener("load", () => registerWorker(), { once: true });
