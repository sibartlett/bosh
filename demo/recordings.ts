import type { components } from "../web/src/schema";
import { priorities, raised } from "../web/src/live/recordings/priorities";
import { newUuid } from "../web/src/profile";
import type { Assets } from "./catalog";
import films from "./media.json";
import { day } from "./clock";
import { libraries, ownerId } from "./household";
import { channel } from "./live";
import { invalid, json, noContent as empty, notFound } from "./respond";
import { lineup } from "./schedule";

type Schema = components["schemas"];
type Rule = Schema["Rule"];
type Recording = Schema["RecordingView"];
type Program = Pick<Schema["ProgramView"], "title" | "start" | "stop" | "new" | "movie">;

/** Started longer after its time than this, a recording is missing its beginning, as on the server. */
const lateAfter = 60_000;

export function demoRecordings(
  startedAt: number,
  programs: (channel: string, from: number, to: number) => Program[],
  assets: Assets,
  ownerName: () => string,
) {
  const owner = { profile: ownerId, profile_name: ownerName() };
  const rule: Rule = {
    ...owner,
    id: "demo-recording-rule",
    library: "shows",
    movie: false,
    kind: "series",
    title: "Caminandes Marathon",
    channel: channel.id,
    channel_name: channel.name,
    padding_before: 0,
    padding_after: 0,
    keep: "all",
    priority: "normal",
    created: startedAt - day,
  };

  const padded = (rule: Rule, item: Pick<Recording, "program_start" | "program_stop">) => ({
    start: item.program_start - rule.padding_before * 1000,
    stop: item.program_stop + rule.padding_after * 1000,
  });
  const make = (
    rule: Rule,
    device: Pick<typeof channel, "id" | "name">,
    program: Omit<Program, "new" | "movie">,
  ): Recording => ({
    ...owner,
    id: newUuid(),
    rule: rule.id,
    library: rule.library,
    channel: device.id,
    channel_name: device.name,
    title: program.title,
    program_start: program.start,
    program_stop: program.stop,
    ...padded(rule, { program_start: program.start, program_stop: program.stop }),
    state: "scheduled",
    conflicts: [],
    incomplete: false,
  });
  const samples: { work: string; as?: Partial<Recording> }[] = [
    { work: "llama-drama", as: { id: "demo-recording", library: "shows", rule: rule.id } },
    { work: "spring" },
    { work: "wing-it" },
  ];
  let recorded: Recording[] = samples.map(({ work, as }, index) => {
    const start = startedAt - (index + 1) * day;
    const { title } = films.find((f) => f.id === work)!;
    return {
      ...make(rule, lineup[index]!, { start, stop: start + assets[work]!.duration, title }),
      library: "movies",
      rule: null,
      ...as,
      work,
      copy: work + "-copy",
      state: "recorded",
    };
  });
  let scheduled: Recording[] = [];
  const rules = new Map([[rule.id, rule]]);
  const skipped = new Map<string, Recording>();
  /** Skips taken back: each comes before what its rule would choose now. */
  const restored = new Set<string>();
  // The sample rule has no chosen airing. Its next slot always comes from the current guide.
  const picks = new Map([[rule.id, { channel: channel.id, start: 0 }]]);
  const byStart = (a: Recording, b: Recording) => a.start - b.start;
  const airs = (channel: string, start: number) => (r: Recording) => r.channel === channel && r.program_start === start;
  const recurring = (r: Pick<Rule, "kind">) => r.kind === "series" || r.kind === "new";
  const duplicate = (rule: Rule) =>
    recurring(rule) &&
    [...rules.values()].some(
      (other) =>
        other.id !== rule.id &&
        other.kind === rule.kind &&
        other.title === rule.title &&
        other.channel === rule.channel,
    );
  const ruleExists = () => invalid("kind", "This profile already has a rule for that, on that channel or any.");
  /** Whether two recordings would need a connection each at once: those of one channel share theirs. */
  const overlap = (a: Recording, b: Recording) => a.channel !== b.channel && a.start < b.stop && a.stop > b.start;
  /**
   * Works out each series' next three airings afresh, as the server does. What's recording stays until it ends. Then
   * come skips taken back, what's started and what's ahead, each only where it needs no second channel at once with
   * those before it. A skip counts as one of the three, and nothing new comes in its time: skipping one frees the
   * connection then.
   */
  function refresh(now: number) {
    for (const [id, item] of skipped) if (item.stop <= now) skipped.delete(id);
    for (const r of rules.values()) {
      if (!recurring(r)) continue;
      const pick = picks.get(r.id)!;
      const from = Math.max(now, pick.start);
      const allowed = (item: Recording) => !r.channel || item.channel === r.channel;
      const own = scheduled.filter((item) => item.rule === r.id);
      const others = scheduled.filter((item) => item.rule !== r.id);
      const skips = [...skipped.values()].filter((item) => item.rule === r.id);
      const taken = own.filter((item) => item.state === "recording");
      const back = own.filter((item) => restored.has(item.id) && allowed(item));
      const started = own.filter((item) => item.start <= now && allowed(item));
      const ahead = lineup
        .filter((c) => (!r.channel || c.id === r.channel) && c.blocks.some((block) => block.title === r.title))
        .flatMap((c) =>
          programs(c.id, from, from + 2 * day)
            .filter((p) => p.start >= from && p.title === r.title && (r.kind !== "new" || p.new))
            .filter((p) => !others.some(airs(c.id, p.start)))
            .map((p) => own.find(airs(c.id, p.start)) ?? make(r, c, p))
            .filter((item) => !skips.some((skip) => overlap(item, skip))),
        );
      const picked = (item: Recording) => Number(airs(pick.channel, pick.start)(item));
      const first = (a: Recording, b: Recording) => a.program_start - b.program_start || picked(b) - picked(a);
      for (const item of [...back.sort(first), ...started.sort(first), ...ahead.sort(first)]) {
        if (taken.length + skips.length >= 3) break;
        const same = airs(item.channel, item.program_start);
        if (!skips.some(same) && !taken.some((other) => same(other) || overlap(item, other))) taken.push(item);
      }
      scheduled = [...others, ...taken];
    }
  }

  // The sample recorder has one connection. Raising priority cannot displace a recording already running.
  function plan(change?: { rule: string; priority: Rule["priority"] }) {
    // One under way can outlive its rule.
    const ruleOf = (r: Recording) => (r.rule ? rules.get(r.rule) : undefined);
    const rank = (r: Recording) =>
      priorities.indexOf(change && change.rule === r.rule ? change.priority : (ruleOf(r)?.priority ?? "normal"));
    const order = [...scheduled].sort(
      (a, b) =>
        Number(b.state === "recording") - Number(a.state === "recording") ||
        rank(b) - rank(a) ||
        byStart(a, b) ||
        (ruleOf(a)?.created ?? 0) - (ruleOf(b)?.created ?? 0),
    );
    const accepted: Recording[] = [];
    const result = order.map((item): Recording => {
      const clashes = accepted.filter((r) => overlap(r, item));
      if (!clashes.length) {
        accepted.push(item);
        return item;
      }
      const at = Math.max(item.start, Math.min(...clashes.map((r) => r.start)));
      return {
        ...item,
        state: "conflict",
        reason: "conflict",
        shortage: { at, required: 2, available: 1 },
        conflicts: clashes
          .filter((r) => r.start <= at && at < r.stop)
          .map((r) => ({ yours: true, recording: r.id, title: r.title, channel_name: r.channel_name })),
      };
    });
    return result.sort(byStart);
  }
  const endedBy = (at: number) => scheduled.filter((item) => item.stop <= at).length;
  /** How many have left the schedule, having ended. */
  let left = 0;
  /**
   * The schedule at one moment. What has ended joins the recordings: recorded, or missed where another had the
   * connection. No video is made, so a recording plays the first of its program's shorts. Then it's refilled, and what
   * can start does: late, where it waited for the connection or was asked for after it began.
   */
  function step(at: number) {
    left += endedBy(at);
    for (const item of plan()) {
      if (item.stop > at) continue;
      // One that waited and then had its end cut short to a time gone by never started, though nothing's in its way now.
      if (item.state !== "recording") recorded.push({ reason: "not_started", ...item, state: "missed" });
      else {
        const { blocks } = lineup.find((c) => c.id === item.channel)!;
        const work = blocks.find((block) => block.title === item.title)!.films[0]!;
        recorded.push({ ...item, state: "recorded", work, copy: work + "-copy" });
      }
    }
    scheduled = scheduled.filter((item) => item.stop > at);
    recorded.sort((a, b) => byStart(b, a));
    for (const rule of rules.values()) {
      if (rule.keep !== "latest") continue;
      const own = recorded.filter((item) => item.rule === rule.id && item.state === "recorded");
      const over = new Set(own.slice(rule.keep_latest ?? own.length));
      recorded = recorded.filter((item) => !over.has(item));
    }
    refresh(at);
    for (const item of plan()) {
      if (item.state !== "scheduled" || item.start > at) continue;
      item.state = "recording";
      item.incomplete = at - item.start > lateAfter;
    }
  }
  // The schedule and what's done to it last for the page, so nothing before it recorded.
  let settled = Date.now();
  /** The schedule as it stands now, after each start and stop since anything last asked, in turn. */
  function settle() {
    const now = Date.now();
    do {
      const times = [...scheduled, ...skipped.values()].flatMap(({ start, stop }) => [start, stop]);
      settled = Math.min(now, ...times.filter((time) => time > settled));
      step(settled);
    } while (settled < now);
    return plan();
  }
  /** Drops a rule, with what it scheduled. One under way records on: stopping it is the recording's own. */
  function dropRule(id: string) {
    picks.delete(id);
    rules.delete(id);
    scheduled = scheduled.filter((item) => item.rule !== id || item.state === "recording");
    for (const [key, item] of skipped) if (item.rule === id) skipped.delete(key);
    for (const item of [...scheduled, ...recorded]) if (item.rule === id) item.rule = null;
  }
  function detail(id: string, current: Recording[]) {
    const found = current.find((item) => item.id === id);
    if (!found) return recorded.find((item) => item.id === id);
    if (found.state !== "conflict" || !found.rule) return found;
    const priority = raised(rules.get(found.rule)!.priority);
    if (!priority) return found;
    const higher = plan({ rule: found.rule, priority });
    const missed = new Set(higher.filter((r) => r.state === "conflict").map((r) => r.id));
    const displaced = current.filter((r) => r.state !== "conflict" && missed.has(r.id)).map((r) => r.title);
    return { ...found, priority_preview: { priority, records: !missed.has(id), displaced, anonymous: 0 } };
  }
  const missing = () => notFound("There’s nothing here.");
  /** How many have ended, whether or not anything has asked since. */
  const ended = () => left + endedBy(Date.now());
  const handle = async (request: Request, url: URL, profile: string): Promise<Response | undefined> => {
    const match = /^\/api\/v1\/live\/(schedule|recordings|rules)(?:\/([^/]+)(\/restore)?)?$/.exec(url.pathname);
    if (!match) return;
    const [, kind, id, restore] = match;
    // Under the owner's name now: it can have changed since.
    owner.profile_name = ownerName();
    for (const item of [...rules.values(), ...scheduled, ...skipped.values(), ...recorded])
      item.profile_name = owner.profile_name;
    // Settle which airings have started before applying any rule changes.
    let current = settle();
    const { method } = request;
    const owns = profile === ownerId;
    const ruleView = (r: Rule): Rule => ({
      ...r,
      next: current.find((item) => item.rule === r.id && item.state === "scheduled")?.start ?? null,
    });

    if (method === "GET") {
      if (id && kind === "rules") {
        const found = owns ? rules.get(id) : undefined;
        return found ? json(ruleView(found)) : missing();
      }
      if (id && kind === "recordings") {
        const found = owns ? detail(id, current) : undefined;
        return found ? json(found) : missing();
      }
      if (kind === "schedule") return json({ items: owns ? current : [] });
      if (kind === "rules") return json({ items: owns ? [...rules.values()].map(ruleView) : [] });
      const items = owns && !url.searchParams.has("after") ? recorded : [];
      return json({ items, total: owns ? recorded.length : 0 });
    }
    if (!owns)
      return json(
        { code: "forbidden", message: `Only ${owner.profile_name} can schedule recordings in the demo.` },
        { status: 403 },
      );

    if (method === "POST" && kind === "rules" && !id) {
      const body = (await request.json()) as Schema["NewRule"];
      if (!["program", "movie", "series", "new"].includes(body.kind)) return;
      const station = lineup.find((c) => c.id === body.channel);
      const program = Number.isFinite(body.start)
        ? programs(body.channel, body.start, body.start + 1).find((p) => p.start === body.start)
        : undefined;
      if (!station || !program || program.stop <= Date.now() || !libraries.some((l) => l.id === body.library))
        return missing();
      const existing = scheduled.find(airs(station.id, program.start));
      const existingRule = existing?.rule && rules.get(existing.rule);
      if (existingRule && !recurring(body)) return json(ruleView(existingRule), { status: 201 });
      const here = body.only_this_channel || !recurring(body);
      const added: Rule = {
        ...owner,
        id: newUuid(),
        channel: here ? station.id : null,
        channel_name: here ? station.name : null,
        library: body.library,
        movie: program.movie,
        kind: body.kind,
        title: program.title,
        padding_before: body.padding_before ?? 0,
        padding_after: body.padding_after ?? 0,
        priority: body.priority ?? "normal",
        keep: body.keep ?? "all",
        keep_latest: body.keep_latest,
        created: Date.now(),
      };
      if (duplicate(added)) return ruleExists();
      rules.set(added.id, added);
      picks.set(added.id, { channel: station.id, start: program.start });
      if (added.kind !== "new" || program.new) {
        if (!existing) scheduled.push(make(added, station, program));
        // One left recording by a rule that's gone is this one's now, as this one asks.
        else if (!existing.rule)
          Object.assign(existing, { rule: added.id, library: added.library, stop: padded(added, existing).stop });
      }
      current = settle();
      return json(ruleView(added), { status: 201 });
    }
    if (!id) return;
    if (method === "PATCH" && kind === "rules") {
      const r = rules.get(id);
      if (!r) return missing();
      const body = (await request.json()) as Schema["RuleChange"];
      if (body.library && !libraries.some((l) => l.id === body.library)) return missing();
      if (recurring(r) && body.only_this_channel != null && body.only_this_channel !== !!r.channel) {
        const pick = picks.get(id)!;
        const station = body.only_this_channel ? lineup.find((c) => c.id === pick.channel) : undefined;
        const channel = station?.id ?? null;
        if (duplicate({ ...r, channel })) return ruleExists();
        r.channel = channel;
        r.channel_name = station?.name ?? null;
        for (const [key, item] of skipped)
          if (item.rule === id && channel && item.channel !== channel) skipped.delete(key);
      }
      r.library = body.library ?? r.library;
      r.priority = body.priority ?? r.priority;
      r.padding_before = body.padding_before ?? r.padding_before;
      r.padding_after = body.padding_after ?? r.padding_after;
      r.keep = body.keep ?? r.keep;
      if (body.keep_latest !== undefined) r.keep_latest = body.keep_latest;
      for (const item of [...scheduled, ...skipped.values()])
        if (item.rule === id && item.state !== "recording") {
          item.library = r.library;
          Object.assign(item, padded(r, item));
        }
      current = settle();
      return json(ruleView(r));
    }
    if (method === "DELETE" && kind === "rules") {
      if (!rules.has(id)) return missing();
      dropRule(id);
      settle();
      return empty();
    }
    if (kind !== "recordings") return;
    if (method === "DELETE" && !restore) {
      const upcoming = scheduled.findIndex((r) => r.id === id);
      if (upcoming >= 0) {
        const item = scheduled.splice(upcoming, 1)[0]!;
        const rule = item.rule ? rules.get(item.rule) : undefined;
        // A rule for one program or movie goes with its recording.
        const gone = rule && !recurring(rule) && url.searchParams.get("ended") !== "true" ? ruleView(rule) : null;
        if (gone) dropRule(gone.id);
        else if (item.rule) skipped.set(id, item);
        settle();
        return json({ rule: gone });
      }
      const completed = recorded.findIndex((r) => r.id === id);
      if (completed < 0) return missing();
      if (url.searchParams.get("ended") !== "true") {
        const words = "This recording has already ended, so there's nothing to stop.";
        return invalid("id", words, { reason: "recording_ended" });
      }
      recorded.splice(completed, 1);
      return json({ rule: null });
    }
    if (method === "POST" && restore) {
      const item = skipped.get(id);
      if (!item) return missing();
      if (item.stop <= Date.now()) return missing();
      skipped.delete(id);
      // The same airing recorded again since it was skipped: that recording stands.
      const again = scheduled.find(airs(item.channel, item.program_start));
      if (!again) {
        // It starts over: while it was stopped, another can have started recording.
        item.state = "scheduled";
        restored.add(id);
        scheduled.push(item);
      }
      return json({
        recording: detail((again ?? item).id, settle()) ?? null,
      } satisfies Schema["RestoredRecording"]);
    }
  };
  step(settled);
  return Object.assign(handle, { ended });
}
