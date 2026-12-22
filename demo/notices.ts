import type { components } from "../web/src/schema";
import { showId, type catalog } from "./catalog";
import { day, hour, relativeTime } from "./clock";
import { badRequest, json, noContent } from "./respond";
import type { State } from "./state";

type Schema = components["schemas"];

// Keep IDs stable when an age limit takes a title out of the profile's history.
const arrivals = ["spring", "charge", showId, "wing-it"];

export function history(data: ReturnType<typeof catalog>, state: State, start: number, owner: boolean): Schema["Page"] {
  const timeFrom = relativeTime(start);
  const items: Schema["Notice"][] = [];
  for (const [index, work] of arrivals.entries()) {
    const episode = work === showId;
    if (episode && !owner) continue;
    const title = data.detail(work)?.title;
    if (!title) continue;
    const latest = data.episodes.at(-1)?.episode;
    const id = index + 1;
    items.unshift({
      id,
      kind: episode ? "new_episodes" : "list_available",
      // The server's words (crates/i18n/locales/en.json, `notifications.story`).
      title: episode ? "New episodes are ready to watch" : "Something in My List is ready to watch",
      body: episode && latest ? `${title} · S${latest.season} E${latest.number}` : title,
      subject: { type: "work", id: work },
      link: "/works/" + work,
      created_at: timeFrom((id - arrivals.length) * day - hour),
      count: 1,
      read: state.read?.[id] ?? id <= 2,
      push_failed: false,
      delivery_failures: [],
    });
  }
  return { items, unread: items.filter((item) => !item.read).length, cutoff: arrivals.length };
}

/** Answers a request under `/api/v1/notifications`. None when the demo doesn't have what it asks for. */
export function noticesRequest(
  method: string,
  url: URL,
  body: Record<string, unknown>,
  page: Schema["Page"],
  state: State,
  save: () => void,
): Response | undefined {
  switch (method + " " + url.pathname.slice("/api/v1/notifications".length)) {
    case "GET ": {
      const unread = url.searchParams.get("unread") === "true";
      return json(unread ? { ...page, items: page.items.filter((item) => !item.read) } : page);
    }
    case "GET /settings":
      return json({
        kinds: { new_episodes: { bosh: true, push: false } },
        summary_at: 540,
      } satisfies Schema["Preferences"]);
    case "GET /destinations":
      return json([]);
    case "POST /read": {
      const { ids, through, read } = body;
      const all = typeof through === "number" && read === true && ids == null;
      const selected =
        Array.isArray(ids) && ids.length > 0 && ids.length <= 500 && ids.every(Number.isInteger) && through == null;
      if (typeof read !== "boolean" || (!all && !selected)) return badRequest("Choose notifications or mark all read.");
      const changes = (state.read ??= {});
      for (const { id } of page.items) {
        if (all ? id <= through : selected && ids.includes(id)) changes[id] = read;
      }
      save();
      return noContent();
    }
  }
}
