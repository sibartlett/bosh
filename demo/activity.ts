import type { components } from "../web/src/schema";

type Schema = components["schemas"];

interface Play {
  play: Schema["PlayView"];
  session: Schema["ActivitySession"];
  /** The session playing on while this one, another quality or track of it, gets ready. */
  from?: string;
  /** Another play took its place, or the profile left: it says no more. */
  closed?: boolean;
}

/** What this visit played, for Activity: a play stays in its history after it ends, whoever is signed in then. */
export function activity() {
  const plays = new Map<string, Play>();
  function stop(id: string) {
    const found = plays.get(id);
    if (!found) return;
    found.closed = true;
    found.play.ended ??= new Date().toISOString();
  }
  /** Carries the play of the session it comes from on, as the server's history does. */
  function takeOver(found: Play) {
    const before = plays.get(found.from!);
    if (before) {
      // Its position too: what it played while this one got ready is counted already.
      const { id, started, position_ms, played_ms, finished } = before.play;
      Object.assign(found.play, { id, started, position_ms, played_ms, finished });
      plays.delete(found.from!);
    }
    delete found.from;
  }
  /** The session heard on `id`'s device: the one before it, while it only gets ready. */
  const heard = (id?: string | null) => (id ? (plays.get(id)?.from ?? id) : undefined);
  /** Starts a session: `last` is its device's, and it plays `beside` the one it `replaces` until it's ready. */
  function start(
    id: string,
    profile: Schema["ProfileView"],
    work: Schema["WorkDetail"],
    position: number,
    options: Pick<Schema["Decision"], "quality" | "reasons">,
    { last, replaces, beside }: { last?: string; replaces?: string | null; beside?: boolean },
  ) {
    const old = heard(replaces);
    const playing = heard(last);
    // One that never got ready was never a play.
    for (const tried of [last, replaces]) if (tried && plays.get(tried)?.from) plays.delete(tried);
    if (playing && playing !== old) stop(playing);
    const before = old ? plays.get(old)?.play : undefined;
    const carried = before && !before.ended && before.work.id === work.id && before.profile.id === profile.id;
    if (old && !carried) stop(old);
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
        work: { ...title, show: work.show && { id: work.show.id, name: work.show.title }, place: work.show },
        library: work.library,
        played_ms: 0,
        finished: false,
      },
      from: carried ? old : undefined,
    });
    if (carried && !beside) takeOver(plays.get(id)!);
  }
  function report(id: string, body: Schema["ReportBody"], finished: boolean) {
    const found = plays.get(id);
    if (!found) return;
    // The last word of a play another took the place of, which can still say it reached the end.
    if (found.closed) {
      const completed = finished && !found.play.finished;
      found.play.finished ||= finished;
      return completed;
    }
    // A player says nothing until it's the one heard.
    if (found.from) takeOver(found);
    const { play, session } = found;
    // Skipping ahead isn't time played: never more than has passed since it started.
    play.played_ms += Math.max(
      0,
      Math.min(body.position_ms - (play.position_ms ?? 0), Date.now() - Date.parse(play.started) - play.played_ms),
    );
    play.position_ms = session.position_ms = body.position_ms;
    const completed = finished && !play.finished;
    play.finished ||= finished;
    // A player still open can go on after it said it stopped (Strict Mode, or Back to a page the browser kept).
    if (body.state === "stopped") play.ended = new Date().toISOString();
    else {
      delete play.ended;
      session.state = body.state;
    }
    return completed;
  }
  const shown = () => [...plays.values()].filter(({ from }) => !from);
  return {
    start,
    stop,
    report,
    /** When a session that stopped did: for one still getting ready, the one heard until then. */
    ended: (id: string) => {
      const at = plays.get(heard(id) ?? "")?.play.ended;
      return at ? Date.parse(at) : undefined;
    },
    stopAll: () => [...plays.keys()].forEach(stop),
    sessions: () =>
      shown()
        .filter(({ play }) => !play.ended)
        .map(({ session }) => session),
    history: () =>
      shown()
        .map(({ play }) => play)
        .reverse(),
  };
}
