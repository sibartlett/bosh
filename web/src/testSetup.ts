// How long the client's tests wait, set once for every test file
// (vite.config.ts's `test.setupFiles`). The defaults, a second, are
// enough on a quiet machine but not on a busy one: a test run beside
// others, or beside the server's tests, or on a shared CI runner, can
// take several seconds to load a lazy page or render a list. A wait that
// passes returns as soon as it does, so a longer limit costs nothing
// unless the test was going to fail anyway.
import { configure } from "@testing-library/react";
import { afterEach, vi } from "vitest";
import { i18n, LATER, loadWords } from "./i18n";
import { forgetScrollPlaces } from "./shell/scrollPlace";
import { forgetSidebar } from "./shell/sidebar";
import { forgetTheme } from "./shell/theme";
import { forgetAnnounced } from "./ui/backOut";

/** How long a wait for the page to show something may take, in ms. */
export const WAIT_MS = 5000;

// jsdom has these methods but can't scroll or play media. Tests that model
// scrolling, playback or a refusal replace these defaults with their own.
window.scrollTo = () => {};
window.scrollBy = () => {};
HTMLMediaElement.prototype.load = () => {};
HTMLMediaElement.prototype.play = async () => {};
HTMLMediaElement.prototype.pause = () => {};

// findBy… and waitFor from Testing Library.
configure({ asyncUtilTimeout: WAIT_MS });

// vi.waitFor and vi.waitUntil have no setting of their own: a limit
// given in the call still wins, so a probe that expects nothing can
// give itself a short one.
type Options = number | { timeout?: number; interval?: number } | undefined;
const withLimit = (options: Options) =>
  typeof options === "number" ? { timeout: options } : { ...options, timeout: options?.timeout ?? WAIT_MS };
const waitFor = vi.waitFor;
const waitUntil = vi.waitUntil;
vi.waitFor = ((callback, options?: Options) => waitFor(callback, withLimit(options))) as typeof vi.waitFor;
vi.waitUntil = ((callback, options?: Options) => waitUntil(callback, withLimit(options))) as typeof vi.waitUntil;

// The words pages loaded on demand bring (i18n.ts), there from the start:
// a test may draw such a page directly. i18n.test.tsx checks each page
// asks for those it shows.
await loadWords(LATER);

// A key the client asks for that English lacks fails the test that asked:
// `tsc` catches a key written out, this one made at run time
// (specs/web.md#languages).
const missing: string[] = [];
i18n.options.saveMissing = true;
i18n.on("missingKey", (_languages, namespace, key) => missing.push(`${namespace}:${key}`));
afterEach(() => {
  const asked = missing.splice(0);
  if (asked.length) throw new Error(`Not in the English catalog: ${[...new Set(asked)].join(", ")}`);
});

// This page's light-or-dark choice (shell/theme.ts) starts from what's kept in each test.
afterEach(() => forgetTheme());

// So does the sidebar's (shell/sidebar.ts).
afterEach(() => forgetSidebar());

// And where pages were scrolled (shell/scrollPlace.ts).
afterEach(() => forgetScrollPlaces());

// And what a dialog's Save said (ui/backOut.tsx), heard after it closed.
afterEach(() => forgetAnnounced());
