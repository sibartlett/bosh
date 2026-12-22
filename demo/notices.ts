import type { components } from "../web/src/schema";
import { showId, type catalog } from "./catalog";
import { day, hour, relativeTime } from "./clock";
import type { State } from "./state";

type Schema = components["schemas"];

// Keep IDs stable when an age limit takes a title out of the profile's history.
const arrivals = ["spring", "charge", showId, "wing-it"];

export function history(
  data: ReturnType<typeof catalog>,
  state: State,
  start: number,
  owner: boolean,
  unreadOnly: boolean,
): Schema["Page"] {
  const timeFrom = relativeTime(start);
  const items: Schema["Notice"][] = [];
  for (const [index, work] of arrivals.entries()) {
    const episode = work === showId;
    if (episode && !owner) continue;
    const film = data.detail(work);
    if (!film) continue;
    const id = index + 1;
    items.unshift({
      id,
      kind: episode ? "new_episodes" : "list_available",
      title: film.title,
      body: episode ? "New episode: Llamigos" : "Now available to watch",
      subject: { type: "work", id: work },
      link: "/works/" + work,
      created_at: timeFrom((id - arrivals.length) * day - hour),
      count: 1,
      read: state.read?.[id] ?? id <= 2,
      push_failed: false,
      delivery_failures: [],
    });
  }
  const unread = items.filter((item) => !item.read);
  return { items: unreadOnly ? unread : items, unread: unread.length, cutoff: arrivals.length };
}
