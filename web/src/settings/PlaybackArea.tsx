// Settings → Playback, whole for phase 1a: the transcoder as it reports
// itself, its limits (the hardware's defaults, or numbers set here), video
// conversion on or off, and what's done with picture subtitles a player
// can't draw. Each saves when it changes; none needs a restart.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { api, call } from "../api";
import type { components } from "../schema";
import { Badge, Button, Notice, NumberStepper, Problem, Skeleton, Switch } from "../ui";
import { aboutFields, AreaHead, asError, fieldError, Section, useSay } from "./common";

type View = components["schemas"]["PlaybackSettingsView"];
type Change = components["schemas"]["PlaybackSettingsChange"];
type Limit = components["schemas"]["LimitView"];

export const playbackQuery = {
  queryKey: ["settings", "playback"],
  queryFn: () => call(api.GET("/api/v1/playback/settings")),
};

export function PlaybackArea() {
  const settings = useQuery(playbackQuery);
  return (
    <div className="flex flex-col gap-section" aria-busy={settings.isPending || undefined}>
      <AreaHead area="playback" />
      {settings.error && <Problem error={settings.error} retry={() => void settings.refetch()} />}
      {settings.isPending && <Skeleton className="h-64 w-full max-w-[44rem]" />}
      {settings.data && <PlaybackForm view={settings.data} />}
    </div>
  );
}

/** One part's changes: saved one at a time with the others, in order; its
 * own error and its own "Saved", cleared as a change starts. */
function usePart(words = "Saved.") {
  const client = useQueryClient();
  const say = useSay();
  const [saved, setSaved] = useState(false);
  // Each field's failures, so what shows it shows what's saved again.
  const [failures, setFailures] = useState<Record<string, number>>({});
  const save = useMutation({
    scope: { id: "playback-settings" },
    mutationFn: ({ change }: { change: Change; said?: string }) => call(api.PATCH("/api/v1/playback/settings", { body: change })),
    onMutate: () => setSaved(false),
    onError: (_error, { change }) =>
      setFailures((was) => {
        const now = { ...was };
        for (const field of Object.keys(change)) now[field] = (now[field] ?? 0) + 1;
        return now;
      }),
    onSuccess: (answer, { said }) => {
      client.setQueryData(playbackQuery.queryKey, answer);
      setSaved(true);
      say(said ?? words);
    },
  });
  return {
    saved: saved && !save.isPending,
    error: save.error,
    failures,
    change: (change: Change, said?: string) => save.mutate({ change, said }),
  };
}

function PlaybackForm({ view }: { view: View }) {
  const limits = usePart();
  const conversion = usePart();
  const subtitles = usePart();
  const transcoder = view.transcoder;
  const setLimits = view.video_conversions.set != null || view.streams.set != null;

  return (
    <>
      <Section
        id="transcoder"
        title="Transcoder"
        badge={transcoder ? <Badge tone="count">Running</Badge> : <Badge tone="danger">Not running</Badge>}
      >
        <p className="text-base text-ink-soft">
          Converts what a device can't play as it is. It runs FFmpeg, started and managed by Bosh beside it.
        </p>
        {transcoder ? (
          <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-base">
            <dt className="text-ink-soft">Hardware found</dt>
            <dd>
              {transcoder.hardware.length > 0 ? (
                <span className="font-mono">{transcoder.hardware.join(", ")}</span>
              ) : (
                "None: it converts on the processor"
              )}
            </dd>
            <dt className="text-ink-soft">Cores</dt>
            <dd>{transcoder.cores}</dd>
            <dt className="text-ink-soft">Version</dt>
            <dd>
              {transcoder.version}
              {transcoder.ffmpeg && <span className="text-muted"> · FFmpeg {transcoder.ffmpeg}</span>}
            </dd>
          </dl>
        ) : (
          <Notice tone="trouble" title="The transcoder isn't running.">
            Copies that need converting can't play. Bosh starts it again by itself; its log says why it stopped.
          </Notice>
        )}
      </Section>

      <Section id="limits" title="Limits" saved={limits.saved}>
        <p className="text-base text-ink-soft">
          How much it does at once. The defaults follow the hardware: with a hardware encoder, 4 video conversions,
          else 1 for every 4 cores; all streams, twice that, since copying and converting audio are cheap.
        </p>
        <div className="flex flex-wrap gap-6">
          <Stepper
            revision={limits.failures.video_conversions}
            label="Video conversions"
            limit={view.video_conversions}
            hint={(d) => `Default ${d}. Each one plays to one device.`}
            error={fieldError(limits.error, "video_conversions")}
            onChange={(n) => limits.change({ video_conversions: n })}
          />
          <Stepper
            revision={limits.failures.streams}
            label="All streams"
            limit={view.streams}
            hint={(d) => `Default ${d}: video conversions, and streams whose video plays as it is.`}
            error={fieldError(limits.error, "streams")}
            onChange={(n) => limits.change({ streams: n })}
          />
        </div>
        {setLimits && (
          <Button
            kind="quiet"
            className="self-start"
            onClick={() => limits.change({ video_conversions: null, streams: null }, "Saved. The limits follow the hardware again.")}
          >
            Use the defaults
          </Button>
        )}
        <Failed error={limits.error} />
      </Section>

      <Section id="conversion" title="Video conversion" saved={conversion.saved}>
        <Switch
          label="Convert video for devices that can't play it"
          checked={view.convert_video}
          hint={
            view.convert_video
              ? "On: a device gets every copy, converted where it needs to be."
              : "Off: devices play only copies whose video they can play as it is, and say why when they can't. Audio is still converted."
          }
          onChange={(on) => conversion.change({ convert_video: on }, `Video conversion ${on ? "on" : "off"}. Saved.`)}
        />
        <Failed error={conversion.error} />
      </Section>

      <Section id="subtitles" title="Subtitles" saved={subtitles.saved}>
        <fieldset className="flex flex-col gap-3">
          <legend className="mb-2 text-sm font-semibold text-ink-soft">
            Picture subtitles (PGS, VobSub, DVB), for players that can't draw them
          </legend>
          {(
            [
              ["burn", "Burn them into the picture", "Converts the video while they show"],
              ["off", "Leave them out on those players", "Text subtitles still show"],
            ] as const
          ).map(([value, label, line]) => (
            <label key={value} className="flex min-h-11 cursor-pointer items-start gap-3">
              <input
                type="radio"
                name="picture-subtitles"
                value={value}
                className="mt-1 size-5 accent-primary"
                checked={view.picture_subtitles === value}
                onChange={() => subtitles.change({ picture_subtitles: value })}
              />
              <span className="flex flex-col">
                <span className="text-md text-ink">{label}</span>
                <span className="text-sm text-muted">{line}</span>
              </span>
            </label>
          ))}
        </fieldset>
        {transcoder && !transcoder.burns_pictures && (
          <p className="text-sm text-muted">This transcoder can't burn picture subtitles in, so they're left out either way.</p>
        )}
        <Failed error={subtitles.error} />
      </Section>
    </>
  );
}

/** A part's failure that isn't about one field, under it. */
function Failed({ error }: { error: unknown }) {
  if (!error || aboutFields(error)) return null;
  return <Problem error={asError(error)} />;
}

/** A limit, with − and +: kept within 1 and the most it can be, saved as it changes. */
function Stepper(props: {
  label: string;
  limit: Limit;
  hint: (byDefault: number | string) => string;
  error?: string;
  revision?: number;
  onChange: (n: number) => void;
}) {
  const shown = props.limit.set ?? props.limit.value ?? props.limit.default ?? 1;
  return (
    <div className="flex flex-col gap-1.5">
      <NumberStepper
        label={props.label}
        value={shown}
        min={1}
        max={props.limit.at_most}
        hint={props.hint(props.limit.default ?? "unknown until the transcoder runs")}
        revision={props.revision}
        onChange={props.onChange}
      />
      {props.error && (
        <p role="alert" className="text-sm text-danger">
          {props.error}
        </p>
      )}
    </div>
  );
}
