// Setup's "Playback" (specs/web.md#first-run-setup;
// mockups/web/signin.html, setupScreens.playback): what the transcoder
// found (a hardware encoder or not, the processor's cores) and the limits
// that follow, to confirm or change. The last step: Finish setup keeps
// the defaults, which is what skipping it would mean. Settings → Playback
// holds the same later.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { useOpened } from "../ui/useOpened";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import { inTurn } from "../askedAs";
import { andList, count } from "../format";
import type { components } from "../schema";
import { aboutFields, asError, fieldError } from "../settings/common";
import { LimitStepper, limitShown } from "../settings/limits";
import { ChipUnknown } from "../settings/PlaybackArea";
import { CastingNotices, networkQuery } from "../settings/NetworkArea";
import { playbackQuery } from "../settings/playback";
import { Lede, Panel, Title } from "../signin/Door";
import { Button, cx, Icon, Notice, Problem, Skeleton, Switch, type IconName } from "../ui";
import { LookingMeanwhile } from "./PlexStep";
import { pathOf, stepInSentence } from "./progress";
import { StepActions, type StepProps } from "./SetupPage";

/** Docker's options to pass a graphics card in, as it takes them: the same in every language. */
const PASS_DEVICE = "--device /dev/dri";
const PASS_GPUS = "--gpus all";

type View = components["schemas"]["PlaybackSettingsView"];
type Transcoder = components["schemas"]["TranscoderView"];

/** Hardware encoders by FFmpeg's suffix, as people know them: their makers' names, the same in every language. */
/* eslint-disable bosh/no-literal-words -- encoders' names */
const encoders: [RegExp, string][] = [
  [/_qsv$/, "Intel Quick Sync"],
  [/_nvenc$/, "NVIDIA NVENC"],
  [/_vaapi$/, "VA-API"],
  [/_videotoolbox$/, "Apple VideoToolbox"],
  [/_amf$/, "AMD AMF"],
  [/_rkmpp$/, "Rockchip MPP"],
  [/_v4l2m2m$/, "V4L2"],
  [/_mf$/, "Media Foundation"],
];
/* eslint-enable bosh/no-literal-words */

/** The hardware encoders found, by name, each once ("Intel Quick Sync"). */
export function encoderNames(hardware: string[]): string[] {
  const names = hardware.map((h) => encoders.find(([suffix]) => suffix.test(h))?.[1] ?? h);
  return [...new Set(names)];
}

export function PlaybackStep(props: StepProps) {
  const { t } = useTranslation("setup");
  const settings = useQuery(playbackQuery);
  // Retrying the hardware check restarts the limits form, but keeps this choice.
  const [casting, setCasting] = useState<boolean>();
  const path = pathOf(props.progress);
  const skipped = props.progress.skipped
    .filter((s) => s !== "playback" && s !== "start" && path.includes(s))
    .map(stepInSentence);
  const skippedLine = skipped.length > 0 ? t("playback.skipped", { steps: andList(skipped) }) : undefined;
  return (
    <Panel>
      <Title>{t("playback.title")}</Title>
      <Lede>{t("playback.lede")}</Lede>
      {props.notice}
      <LookingMeanwhile progress={props.progress} />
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
              {skippedLine && <p className="mt-6 text-sm text-muted">{skippedLine}</p>}
              <StepActions main={t("playback.finish")} />
            </form>
          )}
        </>
      )}
      {settings.isPending && <Skeleton className="mt-8 h-80 w-full" />}
      {settings.data && (
        <PlaybackForm
          // What Try again finds starts the form over: its limits and whether they show.
          key={String(!!settings.data.transcoder)}
          {...props}
          casting={casting}
          setCasting={setCasting}
          view={settings.data}
          retrying={settings.isFetching}
          retry={() => void settings.refetch()}
          skippedLine={skippedLine}
        />
      )}
    </Panel>
  );
}

function PlaybackForm(
  props: StepProps & {
    casting: boolean | undefined;
    setCasting: (value: boolean) => void;
    view: View;
    retrying: boolean;
    retry: () => void;
    skippedLine?: string;
  },
) {
  const client = useQueryClient();
  const { t } = useTranslation("setup");
  const { view } = props;
  const network = useQuery(networkQuery);
  const { casting, setCasting } = props;
  const transcoder = view.transcoder ?? null;
  const [conversions, setConversions] = useState(() => limitShown(view.video_conversions));
  const [streams, setStreams] = useState(() => limitShown(view.streams));
  const [fewer, setFewer] = useState(false);
  const save = useMutation({
    mutationFn: (change: components["schemas"]["PlaybackSettingsChange"]) => {
      const playback = async () => {
        const answer = await call(api.PATCH("/api/v1/playback/settings", { body: change }));
        client.setQueryData(playbackQuery.queryKey, answer);
      };
      const cast = async () => {
        const answer = await call(api.PATCH("/api/v1/network/settings", { body: { casting } }));
        client.setQueryData(networkQuery.queryKey, answer);
      };
      return inTurn([
        ...(Object.keys(change).length ? [playback] : []),
        ...(casting !== undefined && casting !== network.data?.casting ? [cast] : []),
      ]);
    },
    onSuccess: props.next,
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (save.isPending) return;
    if (transcoder && streams < conversions) return setFewer(true);
    // Only what was changed is set; what's left follows the hardware.
    const change: components["schemas"]["PlaybackSettingsChange"] = {};
    if (conversions !== limitShown(view.video_conversions)) change.video_conversions = conversions;
    if (streams !== limitShown(view.streams)) change.streams = streams;
    if (!Object.keys(change).length && casting === undefined) return props.next();
    save.mutate(change);
  };
  const hardware = transcoder ? encoderNames(transcoder.hardware) : [];
  const limits = useOpened(fewer || aboutFields(save.error), !hardware.length);
  return (
    <>
      {!transcoder && (
        <Notice
          tone="problem"
          alert
          title={t("playback.noTranscoder")}
          className="mt-6"
          action={
            <Button kind="secondary" busy={props.retrying && t("playback.tryingAgain")} onClick={props.retry}>
              {t("playback.tryAgain")}
            </Button>
          }
        >
          {t("playback.noTranscoderMore")}
        </Notice>
      )}
      {transcoder && hardware.length === 0 && (
        <Notice tone="trouble" title={t("playback.slow")} className="mt-6">
          <p>
            <Trans
              t={t}
              i18nKey="playback.passIn"
              components={{
                device: <code className="font-mono">{PASS_DEVICE}</code>,
                gpus: <code className="font-mono">{PASS_GPUS}</code>,
              }}
            />
          </p>
        </Notice>
      )}

      {transcoder?.rockchip_chip_unknown && <ChipUnknown hidden={transcoder.rockchip_chip_hidden} className="mt-6" />}
      <form onSubmit={submit} noValidate aria-busy={save.isPending || undefined}>
        {transcoder && (
          <details className="mt-6 rounded-lg bg-sunken p-5" {...limits}>
            <summary className="cursor-pointer font-semibold">
              {t("playback.limits")} ·{" "}
              <span className="font-normal">
                {t("playback.conversionCount", { count: conversions })}, {t("playback.streamCount", { count: streams })}
              </span>
            </summary>
            <Found transcoder={transcoder} hardware={hardware} />
            <fieldset className="mt-6 min-w-0 border-0 p-0">
              <legend className="p-0 font-sans text-md font-semibold">{t("playback.atOnce")}</legend>
              <div className="mt-4 flex flex-col gap-4">
                <LimitStepper
                  label={t("playback.conversions")}
                  limit={view.video_conversions}
                  value={conversions}
                  hint={() =>
                    hardware.length > 0 ? t("playback.conversionsHardware") : t("playback.conversionsCores")
                  }
                  error={fieldError(save.error, "video_conversions")}
                  onChange={(n) => {
                    setConversions(n);
                    setFewer(false);
                  }}
                />
                <LimitStepper
                  label={t("playback.streams")}
                  limit={view.streams}
                  value={streams}
                  hint={() => t("playback.streamsHint")}
                  error={fewer ? t("playback.fewer") : fieldError(save.error, "streams")}
                  onChange={(n) => {
                    setStreams(n);
                    setFewer(false);
                  }}
                />
              </div>
            </fieldset>
          </details>
        )}
        {network.isPending && <Skeleton className="mt-6 h-12 w-full" />}
        {network.data && (
          <div className="mt-6 flex flex-col gap-4">
            <Switch
              label={t("playback.cast")}
              hint={t("playback.castHint")}
              checked={casting ?? network.data.casting}
              onChange={setCasting}
              disabled={save.isPending}
            />
            <CastingNotices status={network.data} />
          </div>
        )}
        {network.error && <Problem className="mt-6" error={network.error} retry={() => void network.refetch()} />}
        {save.error && !aboutFields(save.error) && <Problem className="mt-6" error={asError(save.error)} />}
        {props.skippedLine && <p className="mt-6 text-sm text-muted">{props.skippedLine}</p>}
        <StepActions main={t("playback.finish")} busy={save.isPending && t("playback.finishing")} />
      </form>
    </>
  );
}

function Found({ transcoder, hardware }: { transcoder: Transcoder; hardware: string[] }) {
  const { t } = useTranslation("setup");
  const rows: [string, IconName, string, boolean][] = [
    [t("playback.found.transcoder"), "check", t("playback.found.running"), true],
    [
      t("playback.found.encoder"),
      hardware.length > 0 ? "check" : "minus",
      hardware.length > 0 ? andList(hardware) : t("playback.found.noEncoder"),
      hardware.length > 0,
    ],
    [
      t("playback.found.processor"),
      "processor",
      t("playback.found.cores", { count: transcoder.cores, shown: count(transcoder.cores) }),
      false,
    ],
  ];
  return (
    <section aria-labelledby="found-title" className="mt-8 rounded-lg bg-sunken p-6 max-wide:px-4 max-wide:py-5">
      <h2 id="found-title" className="font-sans text-md font-semibold tracking-normal">
        {t("playback.found.title")}
      </h2>
      <dl className="mt-3">
        {rows.map(([term, icon, value, yes], i) => (
          <div
            key={term}
            className={cx(
              "grid gap-x-4 gap-y-1 py-3 wide:grid-cols-[minmax(0,10rem)_1fr]",
              i > 0 ? "border-t border-line" : "pt-1",
            )}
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
