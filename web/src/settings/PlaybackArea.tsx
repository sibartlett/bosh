// Settings → Playback, whole for phase 1a: the transcoder as it reports
// itself (and, on Rockchip in a container that hides the device tree, that
// its engines convert H.264 alone, and the fix), its limits (the
// hardware's defaults, or numbers set here), video conversion on or off,
// and what's done with picture subtitles a player can't draw. Each saves when it changes; none needs a restart.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import { count } from "../format";
import { t } from "../i18n";
import type { components } from "../schema";
import { Badge, Button, Notice, Problem, Skeleton, Switch } from "../ui";
import { aboutFields, AreaHead, asError, fieldError, Section, useSay } from "./common";
import { LimitStepper as Stepper } from "./limits";

type View = components["schemas"]["PlaybackSettingsView"];
type ChipHidden = components["schemas"]["ChipHiddenView"];

/** The security options that show Rockchip's MPP the device tree (deploy/docker). */
const SYSTEMPATHS = "systempaths=unconfined";
/** Where they go: Compose's setting, and docker run's option. */
const COMPOSE_OPTION = "security_opt";
const RUN_OPTION = "--security-opt";
const APPARMOR = "apparmor=unconfined";
/** SELinux's, where its label refuses the device tree. */
const SELINUX = "label=disable";
type Change = components["schemas"]["PlaybackSettingsChange"];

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
function usePart(words = t("settings:playback.saidSaved")) {
  const client = useQueryClient();
  const say = useSay();
  const [saved, setSaved] = useState(false);
  // Each field's failures, so what shows it shows what's saved again.
  const [failures, setFailures] = useState<Record<string, number>>({});
  const save = useMutation({
    scope: { id: "playback-settings" },
    mutationFn: ({ change }: { change: Change; said?: string }) =>
      call(api.PATCH("/api/v1/playback/settings", { body: change })),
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
  const { t } = useTranslation(["settings", "common"]);
  const limits = usePart();
  const conversion = usePart();
  const subtitles = usePart();
  const transcoder = view.transcoder;
  const setLimits = view.video_conversions.set != null || view.streams.set != null;

  return (
    <>
      <Section
        id="transcoder"
        title={t("playback.transcoder")}
        badge={
          transcoder ? (
            <Badge tone="count">{t("playback.running")}</Badge>
          ) : (
            <Badge tone="danger">{t("playback.notRunning")}</Badge>
          )
        }
      >
        <p className="text-base text-ink-soft">{t("playback.transcoderLine")}</p>
        {transcoder ? (
          <dl className="grid grid-cols-[auto_1fr] gap-x-6 gap-y-2 text-base">
            <dt className="text-ink-soft">{t("playback.hardware")}</dt>
            <dd>
              {transcoder.hardware.length > 0 ? (
                <span className="font-mono">{transcoder.hardware.join(t("common:list.separator"))}</span>
              ) : (
                t("playback.noHardware")
              )}
            </dd>
            <dt className="text-ink-soft">{t("playback.cores")}</dt>
            <dd>{count(transcoder.cores)}</dd>
            <dt className="text-ink-soft">{t("playback.version")}</dt>
            <dd>
              {transcoder.version}
              {transcoder.ffmpeg && (
                <span className="text-muted">{` · ${t("playback.ffmpeg", { version: transcoder.ffmpeg })}`}</span>
              )}
            </dd>
          </dl>
        ) : (
          <Notice tone="trouble" title={t("playback.down")}>
            {t("playback.downMore")}
          </Notice>
        )}
        {transcoder?.rockchip_chip_unknown && <ChipUnknown hidden={transcoder.rockchip_chip_hidden} />}
      </Section>

      <Section id="limits" title={t("playback.limits")} saved={limits.saved}>
        <p className="text-base text-ink-soft">{t("playback.limitsLine")}</p>
        <div className="flex flex-wrap gap-6">
          <Stepper
            revision={limits.failures.video_conversions}
            label={t("playback.conversions")}
            limit={view.video_conversions}
            hint={(d) => t("playback.conversionsHint", { default: d })}
            error={fieldError(limits.error, "video_conversions")}
            onChange={(n) => limits.change({ video_conversions: n })}
          />
          <Stepper
            revision={limits.failures.streams}
            label={t("playback.streams")}
            limit={view.streams}
            hint={(d) => t("playback.streamsHint", { default: d })}
            error={fieldError(limits.error, "streams")}
            onChange={(n) => limits.change({ streams: n })}
          />
        </div>
        {setLimits && (
          <Button
            kind="quiet"
            className="self-start"
            onClick={() => limits.change({ video_conversions: null, streams: null }, t("playback.defaultsSaid"))}
          >
            {t("playback.useDefaults")}
          </Button>
        )}
        <Failed error={limits.error} />
      </Section>

      <Section id="conversion" title={t("playback.conversion")} saved={conversion.saved}>
        <Switch
          label={t("playback.convertLabel")}
          checked={view.convert_video}
          hint={view.convert_video ? t("playback.convertOn") : t("playback.convertOff")}
          onChange={(on) =>
            conversion.change(
              { convert_video: on },
              on ? t("playback.conversionOnSaid") : t("playback.conversionOffSaid"),
            )
          }
        />
        <Failed error={conversion.error} />
      </Section>

      <Section id="subtitles" title={t("playback.subtitles")} saved={subtitles.saved}>
        <fieldset className="flex flex-col gap-3">
          <legend className="mb-2 text-sm font-semibold text-ink-soft">{t("playback.pictureSubtitles")}</legend>
          {(
            [
              ["burn", t("playback.burn"), t("playback.burnLine")],
              ["off", t("playback.leaveOut"), t("playback.leaveOutLine")],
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
        {transcoder && !transcoder.burns_pictures && <p className="text-sm text-muted">{t("playback.cantBurn")}</p>}
        <Failed error={subtitles.error} />
      </Section>
    </>
  );
}

/** The fix for each cause the transcoder names; Docker's mask (or none said) names both of Docker's options. */
const CHIP_FIX: Record<
  ChipHidden,
  "playback.chipUnknownMore" | "playback.chipUnknownApparmor" | "playback.chipUnknownSelinux"
> = {
  masked: "playback.chipUnknownMore",
  apparmor: "playback.chipUnknownApparmor",
  selinux: "playback.chipUnknownSelinux",
};

/**
 * Rockchip's video engines can't read the device tree they tell their chip
 * by (a container that hides it), so they convert H.264 alone, and the fix
 * for what hides it (`hidden`): here and in setup's Playback step.
 */
export function ChipUnknown({ hidden, className }: { hidden?: ChipHidden | null; className?: string }) {
  const { t } = useTranslation("settings");
  const fix = CHIP_FIX[hidden ?? "masked"];
  return (
    <Notice tone="trouble" icon="alert" title={t("playback.chipUnknown")} className={className}>
      {/* One paragraph: the notice lays its children out one under another. */}
      <p>
        {t("playback.chipUnknownLead")}{" "}
        <Trans
          t={t}
          i18nKey={fix}
          components={{
            systempaths: <code className="font-mono">{SYSTEMPATHS}</code>,
            apparmor: <code className="font-mono">{APPARMOR}</code>,
            selinux: <code className="font-mono">{SELINUX}</code>,
            compose: <code className="font-mono">{COMPOSE_OPTION}</code>,
            run: <code className="font-mono">{RUN_OPTION}</code>,
          }}
        />
      </p>
    </Notice>
  );
}

/** A part's failure that isn't about one field, under it. */
function Failed({ error }: { error: unknown }) {
  if (!error || aboutFields(error)) return null;
  return <Problem error={asError(error)} />;
}
