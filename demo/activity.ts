import type { components } from "../web/src/schema";

type Schema = components["schemas"];

/** What this visit played, for Activity: a play stays in its history after it ends, whoever is signed in then. */
export function activity() {
  const plays = new Map<string, { play: Schema["PlayView"]; session: Schema["ActivitySession"] }>();
  function stop(id: string) {
    const play = plays.get(id)?.play;
    if (play) play.ended ??= new Date().toISOString();
  }
  function start(
    id: string,
    profile: Schema["ProfileView"],
    work: Schema["WorkDetail"],
    position: number,
    options: Pick<Schema["Decision"], "quality" | "reasons">,
  ) {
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
      started: new Date().toISOString(),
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
        work: { ...title, show: work.show && { id: work.show.id, name: work.show.title } },
        library: work.library,
        played_ms: 0,
        finished: false,
      },
    });
  }
  function report(id: string, body: Schema["ReportBody"], finished: boolean) {
    const found = plays.get(id);
    if (!found || found.play.ended) return;
    const { play, session } = found;
    // Skipping ahead isn't time played: never more than has passed since it started.
    play.played_ms += Math.max(
      0,
      Math.min(body.position_ms - (play.position_ms ?? 0), Date.now() - Date.parse(play.started) - play.played_ms),
    );
    play.position_ms = session.position_ms = body.position_ms;
    play.finished = finished;
    if (body.state === "stopped") stop(id);
    else session.state = body.state;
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
