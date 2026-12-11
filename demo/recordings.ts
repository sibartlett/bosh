import type { components } from "../web/src/schema";
import { newUuid } from "../web/src/profile";
import { day } from "./clock";
import { libraries, ownerId } from "./household";
import { channel } from "./live";
import { json } from "./respond";
import { lineup } from "./schedule";

type Schema = components["schemas"];
type Rule = Schema["Rule"];
type Recording = Schema["RecordingView"];
type Programme = Pick<Schema["ProgramView"], "title" | "start" | "stop">;

export function demoRecordings(
  startedAt: number,
  programmes: (channel: string, from: number, to: number) => Programme[],
  sampleDuration: number,
) {
  const owner = { profile: ownerId, profile_name: "Alex" };
  const rule: Rule = {
    ...owner,
    id: "demo-recording-rule",
    library: "shows",
    kind: "series",
    title: "Caminandes Marathon",
    padding_before: 0,
    padding_after: 0,
    keep: "all",
    priority: "normal",
    created: startedAt - day,
  };
  const past = startedAt - day;
  const make = (rule: Rule, device: Pick<typeof channel, "id" | "name">, program: Programme): Recording => ({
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
  const sample = make(rule, channel, { title: "Llama Drama", start: past, stop: past + sampleDuration });
  const recorded: Recording[] = [
    { ...sample, id: "demo-recording", work: "llama-drama", copy: "llama-drama-copy", state: "recorded" },
  ];
  const coming = programmes(channel.id, startedAt, startedAt + day).find(
    (p) => p.start > startedAt && p.title === rule.title,
  );
  const scheduled: Recording[] = coming ? [{ ...make(rule, channel, coming), id: "demo-next-recording" }] : [];
  const rules = new Map([[rule.id, rule]]);
  const skipped = new Map<string, Recording>();
  const empty = () => new Response(null, { status: 204 });
  const missing = () => json({ code: "not_found", message: "There’s nothing here." }, { status: 404 });

  return async (request: Request, url: URL, profile: string): Promise<Response | undefined> => {
    const match = /^\/api\/v1\/live\/(schedule|recordings|rules)(?:\/([^/]+)(\/restore)?)?$/.exec(url.pathname);
    if (!match) return;
    const [, kind, id, restore] = match;
    const { method } = request;
    const owns = profile === ownerId;
    const ruleView = (r: Rule): Rule => ({
      ...r,
      next: scheduled.find((item) => item.rule === r.id)?.start ?? null,
    });

    if (method === "GET") {
      if (id && kind === "rules") {
        const found = owns ? rules.get(id) : undefined;
        return found ? json(ruleView(found)) : missing();
      }
      if (id && kind === "recordings") {
        const found = owns ? [...scheduled, ...recorded].find((r) => r.id === id) : undefined;
        return found ? json(found) : missing();
      }
      if (kind === "schedule") return json({ items: owns ? scheduled : [] });
      if (kind === "rules") return json({ items: owns ? [...rules.values()].map(ruleView) : [] });
      const items = owns && !url.searchParams.has("after") ? recorded : [];
      return json({ items, total: owns ? recorded.length : 0 });
    }
    if (!owns)
      return json({ code: "forbidden", message: "Only Alex can schedule recordings in the demo." }, { status: 403 });

    if (method === "POST" && kind === "rules" && !id) {
      const body = (await request.json()) as Schema["NewRule"];
      if (body.kind !== "program" && body.kind !== "movie") return;
      const station = lineup.find((c) => c.id === body.channel);
      const program = Number.isFinite(body.start)
        ? programmes(body.channel, body.start, body.start + 1).find((p) => p.start === body.start)
        : undefined;
      if (!station || !program || program.stop <= Date.now() || !libraries.some((l) => l.id === body.library))
        return missing();
      const existing = scheduled.find((r) => r.channel === station.id && r.program_start === program.start);
      const existingRule = existing?.rule && rules.get(existing.rule);
      if (existingRule) return json(ruleView(existingRule), { status: 201 });
      const added: Rule = {
        ...owner,
        id: newUuid(),
        channel: station.id,
        channel_name: station.name,
        library: body.library,
        kind: body.kind,
        title: program.title,
        padding_before: body.padding_before ?? 0,
        padding_after: body.padding_after ?? 0,
        priority: body.priority ?? "normal",
        keep: body.keep ?? "all",
        created: Date.now(),
      };
      rules.set(added.id, added);
      scheduled.push(make(added, station, program));
      scheduled.sort((a, b) => a.start - b.start);
      return json(ruleView(added), { status: 201 });
    }
    if (!id) return;
    if (method === "DELETE" && kind === "rules") {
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
      skipped.delete(id);
      scheduled.push(item);
      scheduled.sort((a, b) => a.start - b.start);
      return json({ recording: item } satisfies Schema["RestoredRecording"]);
    }
  };
}
