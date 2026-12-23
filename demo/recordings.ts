import type { components } from "../web/src/schema";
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
type Program = Pick<Schema["ProgramView"], "title" | "start" | "stop" | "new">;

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

  const make = (rule: Rule, device: Pick<typeof channel, "id" | "name">, program: Omit<Program, "new">): Recording => ({
    ...owner,
    id: newUuid(),
    rule: rule.id,
    library: rule.library,
    channel: device.id,
    channel_name: device.name,
    title: program.title,
    program_start: program.start,
    program_stop: program.stop,
    start: program.start - rule.padding_before * 1000,
    stop: program.stop + rule.padding_after * 1000,
    state: "scheduled",
    conflicts: [],
    incomplete: false,
  });
  const recorded: Recording[] = ["llama-drama", "spring", "wing-it"].map((work, index) => {
    const start = startedAt - (index + 1) * day;
    const { title } = films.find((f) => f.id === work)!;
    const sample = make(rule, lineup[index]!, { start, stop: start + assets[work]!.duration, title });
    return {
      ...sample,
      id: index === 0 ? "demo-recording" : sample.id,
      library: index === 0 ? "shows" : "movies",
      rule: index === 0 ? rule.id : null,
      work,
      copy: work + "-copy",
      state: "recorded",
    };
  });
  const scheduled: Recording[] = [];
  const rules = new Map([[rule.id, rule]]);
  const skipped = new Map<string, Recording>();
  // The sample rule has no chosen airing. Its next slot always comes from the current guide.
  const picks = new Map([[rule.id, { channel: channel.id, start: 0 }]]);
  const byStart = (a: Recording, b: Recording) => a.start - b.start;
  const recurring = (r: Rule) => r.kind === "series" || r.kind === "new";
  const duplicate = (rule: Rule) =>
    recurring(rule) &&
    [...rules.values()].some(
      (other) =>
        other.id !== rule.id && recurring(other) && other.title === rule.title && other.channel === rule.channel,
    );
  const ruleExists = () => invalid("kind", "This profile already has a rule for that, on that channel or any.");
  // Keep a short rolling schedule for each series. An explicit skip survives replanning.
  function refresh() {
    const now = Date.now();
    for (let i = scheduled.length - 1; i >= 0; i--) if (scheduled[i]!.stop <= now) scheduled.splice(i, 1);
    for (const [id, item] of skipped) if (item.stop <= now) skipped.delete(id);
    for (const r of rules.values()) {
      if (!recurring(r)) continue;
      const pending = [...scheduled, ...skipped.values()].filter((item) => item.rule === r.id);
      const slots = 3 - pending.length;
      if (slots <= 0) continue;
      const from = Math.max(now, picks.get(r.id)!.start);
      const options = lineup
        .filter((c) => (!r.channel || c.id === r.channel) && c.blocks.some((block) => block.title === r.title))
        .flatMap((c) =>
          programs(c.id, from, from + 2 * day)
            .filter(
              (p) =>
                p.start > from &&
                p.title === r.title &&
                (r.kind !== "new" || p.new) &&
                !pending.some((item) => item.channel === c.id && item.program_start === p.start) &&
                !scheduled.some((item) => item.channel === c.id && item.program_start === p.start),
            )
            .map((p) => ({ c, p })),
        );
      options.sort((a, b) => a.p.start - b.p.start);
      for (const { c, p } of options.slice(0, slots)) scheduled.push(make(r, c, p));
    }
    scheduled.sort(byStart);
  }

  // The sample recorder has one connection. Raising priority cannot displace a recording already running.
  const priorities: Schema["Priority"][] = ["lowest", "low", "normal", "high", "highest"];
  function plan(change?: { rule: string; priority: Rule["priority"] }) {
    const now = Date.now();
    const rank = (r: Recording) =>
      priorities.indexOf(change && change.rule === r.rule ? change.priority : rules.get(r.rule!)!.priority);
    const order = [...scheduled].sort(
      (a, b) =>
        Number(b.state === "recording") - Number(a.state === "recording") ||
        rank(b) - rank(a) ||
        byStart(a, b) ||
        rules.get(a.rule!)!.created - rules.get(b.rule!)!.created,
    );
    const accepted: Recording[] = [];
    const result = order.map((item): Recording => {
      const clashes = accepted.filter((r) => r.start < item.stop && r.stop > item.start && r.channel !== item.channel);
      if (!clashes.length) {
        accepted.push(item);
        if (!change && item.start <= now) item.state = "recording";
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
  function detail(id: string) {
    const current = plan();
    const found = current.find((item) => item.id === id);
    if (!found) return recorded.find((item) => item.id === id);
    if (found.state !== "conflict" || !found.rule) return found;
    const priority = priorities[priorities.indexOf(rules.get(found.rule)!.priority) + 1];
    if (!priority) return found;
    const higher = plan({ rule: found.rule, priority });
    const missed = new Set(higher.filter((r) => r.state === "conflict").map((r) => r.id));
    const displaced = current.filter((r) => r.state !== "conflict" && missed.has(r.id)).map((r) => r.title);
    return { ...found, priority_preview: { priority, records: !missed.has(id), displaced, anonymous: 0 } };
  }
  const missing = () => notFound("There’s nothing here.");
  return async (request: Request, url: URL, profile: string): Promise<Response | undefined> => {
    const match = /^\/api\/v1\/live\/(schedule|recordings|rules)(?:\/([^/]+)(\/restore)?)?$/.exec(url.pathname);
    if (!match) return;
    const [, kind, id, restore] = match;
    refresh();
    // Under the owner's name now: it can have changed since.
    owner.profile_name = ownerName();
    for (const item of [...rules.values(), ...scheduled, ...skipped.values(), ...recorded])
      item.profile_name = owner.profile_name;
    const { method } = request;
    const owns = profile === ownerId;
    // Settle which airings have started before applying any rule changes.
    let current = plan();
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
        const found = owns ? detail(id) : undefined;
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
      const existing = scheduled.find((r) => r.channel === station.id && r.program_start === program.start);
      const existingRule = existing?.rule && rules.get(existing.rule);
      if (existingRule && !["series", "new"].includes(body.kind)) return json(ruleView(existingRule), { status: 201 });
      const here = body.only_this_channel || body.kind === "program" || body.kind === "movie";
      const added: Rule = {
        ...owner,
        id: newUuid(),
        channel: here ? station.id : null,
        channel_name: here ? station.name : null,
        library: body.library,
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
      if (!existing && (added.kind !== "new" || program.new)) scheduled.push(make(added, station, program));
      refresh();
      current = plan();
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
        // Refill the earliest matching slots, keeping the chosen airing and any recording under way.
        for (let i = scheduled.length - 1; i >= 0; i--) {
          const item = scheduled[i]!;
          if (item.rule === id && item.state !== "recording" && item.program_start !== pick.start)
            scheduled.splice(i, 1);
        }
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
          item.start = item.program_start - r.padding_before * 1000;
          item.stop = item.program_stop + r.padding_after * 1000;
        }
      refresh();
      current = plan();
      return json(ruleView(r));
    }
    if (method === "DELETE" && kind === "rules") {
      picks.delete(id);
      if (!rules.delete(id)) return missing();
      for (let i = scheduled.length - 1; i >= 0; i--) if (scheduled[i]!.rule === id) scheduled.splice(i, 1);
      for (const [key, item] of skipped) if (item.rule === id) skipped.delete(key);
      for (const item of recorded) if (item.rule === id) item.rule = null;
      return empty();
    }
    if (kind !== "recordings") return;
    if (method === "DELETE" && !restore) {
      const upcoming = scheduled.findIndex((r) => r.id === id);
      if (upcoming >= 0) {
        skipped.set(id, scheduled.splice(upcoming, 1)[0]!);
        return empty();
      }
      const completed = recorded.findIndex((r) => r.id === id);
      if (completed < 0) return missing();
      recorded.splice(completed, 1);
      return empty();
    }
    if (method === "POST" && restore) {
      const item = skipped.get(id);
      if (!item) return missing();
      if (item.stop <= Date.now()) return missing();
      skipped.delete(id);
      // The same airing recorded again since it was skipped: that recording stands.
      const again = scheduled.find((r) => r.channel === item.channel && r.program_start === item.program_start);
      if (again) return json({ recording: detail(again.id)! } satisfies Schema["RestoredRecording"]);
      scheduled.push(item);
      scheduled.sort(byStart);
      return json({ recording: detail(item.id)! } satisfies Schema["RestoredRecording"]);
    }
  };
}
