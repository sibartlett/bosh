import type { components } from "../web/src/schema";

type Schema = components["schemas"];

/** What this visit played, for Activity: a play stays in its history after it ends, whoever is signed in then. */
export function activity() {
  // By session. Closed, another play took its place, or the profile left: it says no more.
  const plays = new Map<string, { play: Schema["PlayView"]; session: Schema["ActivitySession"]; closed?: boolean }>();
  function stop(id: string) {
    const found = plays.get(id);
    if (!found) return;
    found.closed = true;
    found.play.ended ??= new Date().toISOString();
  }
  function start(
    id: string,
    profile: Schema["ProfileView"],
    work: Schema["WorkDetail"],
    position: number,
    options: Pick<Schema["Decision"], "quality" | "reasons">,
    replaces?: string | null,
  ) {
    // Another quality or track carries the same play on, as the server's history has it.
    const before = replaces ? plays.get(replaces) : undefined;
    const carried = before?.play.work.id === work.id && before.play.profile.id === profile.id ? before.play : undefined;
    if (replaces && carried) plays.delete(replaces);
    else if (replaces) stop(replaces);
    const title = {
      id: work.id,
      kind: work.kind,
      title: work.title,
      year: work.year,
      season: work.show?.season,
      episode: work.show?.number,
    };
    const common = {
      id,
      started: carried?.started ?? new Date().toISOString(),
      profile: { id: profile.id, name: profile.name },
      device: { kind: "browser" as const, name: "This browser", app: "", version: "" },
      method: "direct" as const,
      position_ms: position,
      duration_ms: work.duration_ms ?? 0,
    };
    plays.set(id, {
      session: {
        ...common,
        work: { ...title, show: work.show?.title, library: work.library?.name },
        state: "playing",
        reasons: options.reasons,
        home: true,
        address: "192.0.2.23",
        quality: options.quality,
        copy: { id: work.copies[0]!.id },
      },
      play: {
        ...common,
        id: carried?.id ?? id,
        work: { ...title, show: work.show && { id: work.show.id, name: work.show.title } },
        library: work.library,
        played_ms: carried?.played_ms ?? 0,
        finished: carried?.finished ?? false,
      },
    });
  }
  function report(id: string, body: Schema["ReportBody"], finished: boolean) {
    const found = plays.get(id);
    if (!found || found.closed) return;
    const { play, session } = found;
    // Skipping ahead isn't time played: never more than has passed since it started.
    play.played_ms += Math.max(
      0,
      Math.min(body.position_ms - (play.position_ms ?? 0), Date.now() - Date.parse(play.started) - play.played_ms),
    );
    play.position_ms = session.position_ms = body.position_ms;
    play.finished ||= finished;
    // A player still open can go on after it said it stopped (Strict Mode, or Back to a page the browser kept).
    if (body.state === "stopped") play.ended = new Date().toISOString();
    else {
      delete play.ended;
      session.state = body.state;
    }
  }
  return {
    start,
    stop,
    report,
    stopAll: () => [...plays.keys()].forEach(stop),
    sessions: () => [...plays.values()].filter(({ play }) => !play.ended).map(({ session }) => session),
    history: () => [...plays.values()].map(({ play }) => play).reverse(),
  };
}
