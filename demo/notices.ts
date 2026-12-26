import type { components } from "../web/src/schema";
import type { catalog } from "./catalog";
import { episodesOf, showId, episodes } from "./series";
import { day, hour, relativeTime } from "./clock";
import films from "./media.json";
import { badRequest, json, noContent } from "./respond";
import type { State } from "./state";

type Schema = components["schemas"];

type Kind = keyof typeof headlines | "new_episodes";

/** Something that became ready to watch during a visit. */
export type Arrival = { kind: Kind; work: string; time: number };
/** The server's words (crates/i18n/locales/en.json, `notifications`). */
const headlines = {
  requests: "Your request is ready to watch",
  download_ready: "Your download is ready",
  list_available: "Something in My List is ready to watch",
};

/** What a story says: its headline then its title, or for an episode its show then its number. */
const said = (kind: keyof typeof headlines, title: string) => ({ title: headlines[kind], body: title });
const saidNew = (show: string, at?: { season?: number | null; number?: number | null } | null) => ({
  title: `1 new episode of ${show}`,
  body:
    at?.season == null || at.number == null
      ? "Ready to watch"
      : at.season === 0
        ? `Special ${at.number}`
        : `Season ${at.season}, episode ${at.number}`,
});

// Keep IDs stable when an age limit takes a title out of the profile's history.
const sampleWorks = ["spring", "charge", showId, "wing-it"];

export function history(
  data: ReturnType<typeof catalog>,
  state: State,
  start: number,
  owner: boolean,
  arrivals: Arrival[],
): Schema["Page"] {
  const timeFrom = relativeTime(start);
  const items: Schema["Notice"][] = [];
  const add = (
    notice: Pick<Schema["Notice"], "id" | "title" | "body" | "created_at" | "read">,
    kind: Kind,
    work: string,
    link = "/works/" + work,
  ) =>
    items.unshift({
      ...notice,
      kind,
      subject: { type: "work", id: work },
      link,
      count: 1,
      push_failed: false,
      delivery_failures: [],
    });
  for (const [index, work] of sampleWorks.entries()) {
    const episode = work === showId;
    if (episode && !owner) continue;
    const title = data.detail(work)?.title;
    if (!title) continue;
    const id = index + 1;
    add(
      {
        id,
        ...(episode ? saidNew(title, data.inShow(showId).at(-1)?.episode) : said("list_available", title)),
        created_at: timeFrom((id - sampleWorks.length) * day - hour),
        read: state.read?.[id] ?? id <= 2,
      },
      episode ? "new_episodes" : "list_available",
      work,
    );
  }
  for (const [id, time] of Object.entries(state.arrivals ?? {})) {
    if (time && time <= Date.now() && data.detail(id)?.following)
      arrivals.push({ kind: "new_episodes", work: episodesOf(id).at(-1)!.id, time });
  }
  for (const { work, time, kind } of arrivals.sort((a, b) => a.time - b.time)) {
    const film = data.detail(work);
    if (!film) continue;
    // By its time, and by its title where several arrive at once.
    const id = time * 100 + [...films, ...episodes].findIndex((film) => film.id === work);
    const { show } = film;
    add(
      {
        id,
        ...(kind === "new_episodes" ? saidNew(show?.title ?? film.title, show) : said(kind, film.title)),
        created_at: new Date(time).toISOString(),
        read: state.read?.[id] ?? false,
      },
      kind,
      work,
      kind === "download_ready" ? "/downloads" : "/works/" + (show?.id ?? work),
    );
  }
  // Requests and episodes outlast the tab the samples are dated from.
  items.sort((a, b) => Date.parse(b.created_at) - Date.parse(a.created_at));
  return {
    items,
    unread: items.filter((item) => !item.read).length,
    cutoff: Math.max(sampleWorks.length, ...items.map((item) => item.id)),
  };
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
        kinds: { new_episodes: { bosh: true, push: false, email: false, ntfy: false, discord: false } },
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
