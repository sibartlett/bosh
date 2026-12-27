// The files a part loaded on demand needs, asked for before its code runs:
// in place of Vite's own helper (vite.config.ts), which asks for each only
// once. Here one that didn't come is asked for again with the next import,
// so a part can open once the network is back (onDemand.tsx).

/** The files asked for: each one's is shared, and gone if it fails. */
const asked = new Map<string, Promise<void>>();

const isStyles = (href: string) => href.endsWith(".css");
/** LoadBoundary.tsx tells it from a fault by its words. */
const failed = (href: string) => new Error(`preload failed: ${href}`);

function ask(href: string): Promise<void> {
  const link = document.createElement("link");
  if (isStyles(href)) link.rel = "stylesheet";
  else {
    link.rel = link.relList.supports("modulepreload") ? "modulepreload" : "preload";
    link.as = "script";
  }
  link.crossOrigin = "";
  link.href = href;
  // The page came with it (index.html).
  if ([...document.querySelectorAll("link")].some((had) => had.href === link.href)) return Promise.resolve();
  return new Promise((resolve, reject) => {
    link.addEventListener("load", () => resolve());
    link.addEventListener("error", () => {
      link.remove();
      reject(failed(href));
    });
    document.head.append(link);
  });
}

/** Fetches a script into the browser's cache, where the import finds it: not a sign-in page in its place. */
async function fetched(href: string): Promise<void> {
  try {
    const answer = await fetch(href);
    const script = /javascript/i.test(answer.headers.get("Content-Type") ?? "");
    await answer.arrayBuffer();
    if (answer.ok && script) return;
  } catch {
    // It didn't come, or stopped partway.
  }
  throw failed(href);
}

function file(name: string): Promise<void> {
  const href = import.meta.env.BASE_URL + name;
  let coming = asked.get(href);
  if (!coming) {
    // Asked for twice before it's given up on, as the import itself would. A
    // script not by a link again: Firefox asks only once for one that failed.
    coming = ask(href).catch(() => (isStyles(href) ? ask(href) : fetched(href)));
    coming.catch(() => asked.delete(href));
    asked.set(href, coming);
  }
  return coming;
}

/**
 * What the build calls for each `import()` that needs `files`. The import
 * waits for its scripts too: once Safari has a module but not one it needs,
 * it won't ask for that one again until the page is reloaded.
 */
export async function __vitePreload<T>(load: () => Promise<T>, files: string[] = []): Promise<T> {
  await Promise.all(files.map(file));
  return load();
}
