// Time the synchronous save, including local storage, apart from fetching and drawing.
import { QueryObserver } from "@tanstack/react-query";
import { newQueryClient } from "../src/queries";
import { keepScreens } from "../src/screens";

export async function measure() {
  localStorage.clear();
  const client = newQueryClient();
  const stop = keepScreens(client);
  // Stable order even on a fast machine.
  let now = 1_800_000_000_000;
  const clock = Date.now;
  Date.now = () => now;
  const show = (queryKey) => new QueryObserver(client, { queryKey, enabled: false }).subscribe(() => {})();
  async function visit(queryKey, data) {
    now++;
    await client.fetchQuery({ queryKey, queryFn: () => data, staleTime: 0 });
    show(queryKey);
  }
  const results = [];
  function save(step) {
    const start = performance.now();
    dispatchEvent(new Event("pagehide"));
    const ms = performance.now() - start;
    results.push({ step, ms, text: localStorage.getItem("bosh-screens") });
  }

  try {
    await visit(["me"], { account: { id: "a" }, profile: { id: "p", limits: "open" } });
    const items = Array.from({ length: 120 }, (_, i) => ({
      id: String(i),
      title: "Movie " + i,
      kind: "movie",
      summary: "A short description. ".repeat(24),
    }));
    const home = { rows: Array.from({ length: 8 }, (_, i) => ({ items: items.slice(i * 12, i * 12 + 24) })) };
    await visit(["home"], home);
    save("Home");
    const grid = { pages: [{ items }, { items }], pageParams: ["", "next"] };
    for (let i = 0; i < 32; i++) await visit(["works", "movies", "filtered", String(i)], grid);
    save("Browse");
    await visit(["works", "movies", "filtered", "32"], grid);
    save("Next filter");
    await visit(["search", "moon"], { titles: items });
    for (let i = 0; i < 8; i++)
      await visit(["collections", "library", String(i), "search", "moon"], { items: items.slice(0, 6) });
    save("Search");
    await client.prefetchQuery({ queryKey: ["work", "1"], queryFn: () => items[1] });
    save("Hover");
    show(["work", "1"]);
    save("Open");
    show(["home"]);
    save("Back");
  } finally {
    stop();
    client.clear();
    Date.now = clock;
  }
  return results;
}
