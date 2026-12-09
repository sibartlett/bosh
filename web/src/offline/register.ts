// Starting the service worker (specs/web.md#the-installed-app): only in a
// secure context (HTTPS, or `localhost`), where browsers allow one. Over
// plain HTTP nothing is registered and the client works as it always has.
import { offlineMark } from "./keep";

/** Registers the worker where it may run; whether it was asked to. */
export function registerWorker(where: { isSecureContext: boolean; navigator: Navigator } = window): boolean {
  if (!where.isSecureContext || !("serviceWorker" in where.navigator)) return false;
  // Its script asked of the server each time, never from the browser's cache.
  where.navigator.serviceWorker.register("/sw.js", { scope: "/", updateViaCache: "none" }).catch(() => {
    // Refused (storage off, a private window): the client as it always was.
  });
  return true;
}

/** Whether the worker opened this page because Bosh couldn't be had (keep.ts). */
export function openedOffline(root: HTMLElement = document.documentElement): boolean {
  return root.hasAttribute(offlineMark);
}
