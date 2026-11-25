// Setup's "Playback" (specs/web.md#first-run-setup;
// mockups/web/signin.html, setupScreens.playback): what the transcoder
// found (a hardware encoder or not, the processor's cores) and the limits
// that follow, to confirm or change. The last step: Finish setup keeps
// the defaults, which is what skipping it would mean. Settings → Playback
// holds the same later.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, call } from "../api";
import type { components } from "../schema";
import { aboutFields, asError, fieldError } from "../settings/common";
import { LimitStepper, limitShown } from "../settings/limits";
import { playbackQuery } from "../settings/PlaybackArea";
import { Lede, Panel, Title } from "../signin/Door";
import { Button, cx, Icon, Notice, Problem, Skeleton, type IconName } from "../ui";
import { stepOf } from "./progress";
import { listed, StepActions, type StepProps } from "./SetupPage";

type View = components["schemas"]["PlaybackSettingsView"];
type Transcoder = components["schemas"]["TranscoderView"];

/** Hardware encoders by FFmpeg's suffix, as people know them. */
const encoders: [RegExp, string][] = [
  [/_qsv$/, "Intel Quick Sync"],
  [/_nvenc$/, "NVIDIA NVENC"],
  [/_vaapi$/, "VA-API"],
  [/_videotoolbox$/, "Apple VideoToolbox"],
  [/_amf$/, "AMD AMF"],
  [/_v4l2m2m$/, "V4L2"],
  [/_mf$/, "Media Foundation"],
];

/** The hardware encoders found, by name, each once ("Intel Quick Sync"). */
export function encoderNames(hardware: string[]): string[] {
  const names = hardware.map((h) => encoders.find(([suffix]) => suffix.test(h))?.[1] ?? h);
  return [...new Set(names)];
}

export function PlaybackStep(props: StepProps) {
  const settings = useQuery(playbackQuery);
  const skipped = props.progress.skipped.filter((s) => s !== "playback").map((s) => stepOf(s).name.toLowerCase());
  return (
    <Panel>
      <Title>Playback</Title>
      <Lede>
        When a device can't play a file as it is, Bosh converts it as it plays. Here's what this computer can do, and how
        much Bosh will take on at once.
      </Lede>
      {props.notice}
      {settings.error && (
        <>
          <Problem className="mt-6" error={settings.error} retry={() => void settings.refetch()} />
          {/* Nothing shown to confirm: finishing leaves Playback skipped, for Settings. */}
          {!settings.data && (
            <form
              onSubmit={(event) => {
                event.preventDefault();
                props.leave();
              }}
            >
              {skipped.length > 0 && (
                <p className="mt-6 text-sm text-muted">You skipped {listed(skipped)}. Skipped steps wait in Settings.</p>
              )}
              <StepActions main="Finish setup" />
            </form>
          )}
        </>
      )}
      {settings.isPending && <Skeleton className="mt-8 h-80 w-full" />}
      {settings.data && (
        <PlaybackForm
          {...props}
          view={settings.data}
          retrying={settings.isFetching}
          retry={() => void settings.refetch()}
          skippedLine={
            skipped.length > 0 ? `You skipped ${listed(skipped)}. Skipped steps wait in Settings.` : undefined
          }
        />
      )}
    </Panel>
  );
}

function PlaybackForm(
  props: StepProps & { view: View; retrying: boolean; retry: () => void; skippedLine?: string },
) {
  const client = useQueryClient();
  const { view } = props;
  const transcoder = view.transcoder ?? null;
  const [conversions, setConversions] = useState(() => limitShown(view.video_conversions));
  const [streams, setStreams] = useState(() => limitShown(view.streams));
  const [fewer, setFewer] = useState(false);
  const save = useMutation({
    mutationFn: (change: components["schemas"]["PlaybackSettingsChange"]) =>
      call(api.PATCH("/api/v1/playback/settings", { body: change })),
    onSuccess: (answer) => {
      client.setQueryData(playbackQuery.queryKey, answer);
      props.next();
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (save.isPending) return;
    if (!transcoder) return props.next();
    if (streams < conversions) return setFewer(true);
    // Only what was changed is set; what's left follows the hardware.
    const change: components["schemas"]["PlaybackSettingsChange"] = {};
    if (conversions !== limitShown(view.video_conversions)) change.video_conversions = conversions;
    if (streams !== limitShown(view.streams)) change.streams = streams;
    if (Object.keys(change).length === 0) return props.next();
    save.mutate(change);
  };
  const hardware = transcoder ? encoderNames(transcoder.hardware) : [];
  return (
    <>
      {!transcoder && (
        <Notice
          tone="problem"
          alert
          title="The transcoder isn't answering."
          className="mt-6"
          action={
            <Button kind="secondary" busy={props.retrying && "Trying again…"} onClick={props.retry}>
              Try again
            </Button>
          }
        >
          Bosh starts it again by itself, and its log says why it stopped. Files a device can play as they are still play.
        </Notice>
      )}
      {transcoder && hardware.length === 0 && (
        <Notice tone="trouble" title="Converting 4K is slow without a hardware encoder." className="mt-6">
          <p>
            If this computer has Intel Quick Sync or a graphics card, the transcoder may not reach it: in Docker, pass it in with{" "}
            <code className="font-mono">--device /dev/dri</code> (Intel and AMD) or <code className="font-mono">--gpus all</code> (NVIDIA).
          </p>
        </Notice>
      )}
      {transcoder && <Found transcoder={transcoder} hardware={hardware} />}
      <form onSubmit={submit} noValidate aria-busy={save.isPending || undefined}>
        {transcoder && (
          <fieldset className="mt-8 min-w-0 border-0 p-0">
            <legend className="p-0 font-sans text-md font-semibold">At once</legend>
            <div className="mt-4 flex flex-col gap-4">
              <LimitStepper
                label="Video conversions"
                limit={view.video_conversions}
                value={conversions}
                hint={() =>
                  `${hardware.length > 0 ? "4 with a hardware encoder." : "1 for every 4 cores without a hardware encoder."} Each one plays to one device.`
                }
                error={fieldError(save.error, "video_conversions")}
                onChange={(n) => {
                  setConversions(n);
                  setFewer(false);
                }}
              />
              <LimitStepper
                label="All streams"
                limit={view.streams}
                value={streams}
                hint={() => "Twice the conversions, since playing a file as it is, or converting only its sound, costs little."}
                error={fewer ? "All streams can't be fewer than the video conversions." : fieldError(save.error, "streams")}
                onChange={(n) => {
                  setStreams(n);
                  setFewer(false);
                }}
              />
            </div>
          </fieldset>
        )}
        {save.error && !aboutFields(save.error) && <Problem className="mt-6" error={asError(save.error)} />}
        {props.skippedLine && <p className="mt-6 text-sm text-muted">{props.skippedLine}</p>}
        <StepActions main="Finish setup" busy={save.isPending && "Finishing setup…"} />
      </form>
    </>
  );
}

function Found({ transcoder, hardware }: { transcoder: Transcoder; hardware: string[] }) {
  const rows: [string, IconName, string, boolean][] = [
    ["Transcoder", "check", `Running, version ${transcoder.version}`, true],
    [
      "Video encoder",
      hardware.length > 0 ? "check" : "minus",
      hardware.length > 0 ? listed(hardware) : "None found, so the processor converts",
      hardware.length > 0,
    ],
    ["Processor", "processor", `${transcoder.cores} ${transcoder.cores === 1 ? "core" : "cores"}`, false],
  ];
  return (
    <section aria-labelledby="found-title" className="mt-8 rounded-lg bg-sunken p-6 max-wide:px-4 max-wide:py-5">
      <h2 id="found-title" className="font-sans text-md font-semibold tracking-normal">
        What Bosh found
      </h2>
      <dl className="mt-3">
        {rows.map(([term, icon, value, yes], i) => (
          <div
            key={term}
            className={cx("grid gap-x-4 gap-y-1 py-3 wide:grid-cols-[minmax(0,10rem)_1fr]", i > 0 ? "border-t border-line" : "pt-1")}
          >
            <dt className="text-sm font-medium text-ink-soft">{term}</dt>
            <dd className="flex items-start gap-2 text-base">
              <Icon name={icon} className={cx("mt-0.5 size-[18px]", yes ? "text-accent" : "text-ink-soft")} />
              <span>{value}</span>
            </dd>
          </div>
        ))}
      </dl>
    </section>
  );
}
