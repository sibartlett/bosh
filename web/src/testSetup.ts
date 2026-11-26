// How long the client's tests wait, set once for every test file
// (vite.config.ts's `test.setupFiles`). The defaults, a second, are
// enough on a quiet machine but not on a busy one: a test run beside
// others, or beside the server's tests, or on a shared CI runner, can
// take several seconds to load a lazy page or render a list. A wait that
// passes returns as soon as it does, so a longer limit costs nothing
// unless the test was going to fail anyway.
import { configure } from "@testing-library/react";
import { vi } from "vitest";

/** How long a wait for the page to show something may take, in ms. */
export const WAIT_MS = 5000;

// findBy… and waitFor from Testing Library.
configure({ asyncUtilTimeout: WAIT_MS });

// vi.waitFor and vi.waitUntil have no setting of their own: a limit
// given in the call still wins, so a probe that expects nothing can
// give itself a short one.
type Options = number | { timeout?: number; interval?: number } | undefined;
const withLimit = (options: Options) => (typeof options === "number" ? { timeout: options } : { ...options, timeout: options?.timeout ?? WAIT_MS });
const waitFor = vi.waitFor;
const waitUntil = vi.waitUntil;
vi.waitFor = ((callback, options?: Options) => waitFor(callback, withLimit(options))) as typeof vi.waitFor;
vi.waitUntil = ((callback, options?: Options) => waitUntil(callback, withLimit(options))) as typeof vi.waitUntil;
