// The parts of the client loaded on demand (pages, menus, the player), and
// loaded again where one failed: a dropped connection mustn't leave a page
// broken until a full reload (specs/web.md#performance). preload.ts asks
// again for the files each needs.
import { lazy, useContext, useMemo, type ComponentType, type LazyExoticComponent } from "react";
import { Visit } from "./ui";

/** Loads once: later calls share it; a failure lets the next try again. */
export function once<T>(load: () => Promise<T>): () => Promise<T> {
  let loading: Promise<T> | null = null;
  return () => {
    loading ??= load().catch((error: unknown) => {
      loading = null;
      throw error;
    });
    return loading;
  };
}

/**
 * A component loaded when it's first shown, inside a `Suspense` and a
 * `LoadBoundary`. React keeps a `lazy` whose import failed as it is, for
 * good: here the visit that saw the failure keeps it, so the boundary can
 * say so, and the next visit asks again.
 */
export function onDemand<M, P extends object>(load: () => Promise<M>, select: (module: M) => ComponentType<P>) {
  const loaded = once(load);
  let latest: LazyExoticComponent<ComponentType<P>> | undefined;
  const ask = () =>
    lazy(async () => {
      try {
        return { default: select(await loaded()) };
      } catch (error) {
        latest = undefined;
        throw error;
      }
    });
  const seen = new WeakMap<object, LazyExoticComponent<ComponentType<P>>>();
  return function OnDemand(props: P) {
    const visit = useContext(Visit);
    let View = seen.get(visit);
    if (!View) seen.set(visit, (View = latest ??= ask()));
    const Shown = View;
    // The same element for the same props: a new visit alone doesn't draw the page again.
    return useMemo(() => <Shown {...props} />, [Shown, props]);
  };
}
