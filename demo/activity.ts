import type { components } from "../web/src/schema";
type Schema = components["schemas"];

/** A play stays in history after its last report, even after switching profiles. */
export function activity() {
  const plays = new Map<string, Schema["PlayView"]>();
  const active = new Map<string, Schema["ActivitySession"]>();
  function stop(id: string) {
    const play = plays.get(id);
    if (play && !play.ended) play.ended = new Date().toISOString();
    active.delete(id);
  }
  function start(
    id: string,
    profile: Schema["ProfileView"],
    work: Schema["WorkDetail"],
    position: number,
    options: Pick<Schema["Decision"], "quality" | "reasons">,
  ) {
    const started = new Date().toISOString();
    const who = { id: profile.id, name: profile.name };
    const device = { kind: "browser" as const, name: "This browser", app: "", version: "" };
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
      started,
      profile: who,
      device,
      method: "direct" as const,
      position_ms: position,
      duration_ms: work.duration_ms ?? 0,
    };
    active.set(id, {
      ...common,
      work: { ...title, show: work.show?.title, library: work.library?.name },
      state: "playing",
      reasons: options.reasons,
      home: true,
      address: "192.0.2.23",
      quality: options.quality,
      copy: { id: work.copies[0]!.id },
    });
    plays.set(id, {
      ...common,
      work: { ...title, show: work.show && { id: work.show.id, name: work.show.title } },
      library: work.library,
      played_ms: 0,
      finished: false,
    });
  }
  function report(id: string, body: Schema["ReportBody"], finished: boolean) {
    const play = plays.get(id);
    const session = active.get(id);
    if (!play || !session) return;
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
    stopAll: () => active.forEach((s) => stop(s.id)),
    sessions: () => [...active.values()],
    history: () => [...plays.values()].reverse(),
  };
}
