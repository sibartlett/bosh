// Settings → Playback, whole for phase 1a: the transcoder as it reports
// itself (and, on Rockchip in a container that hides the device tree, that
// its engines convert H.264 alone, and the fix), its limits (the
// hardware's defaults, or numbers set here), video conversion on or off,
// what's done with picture subtitles a player can't draw, and the space
// converted downloads may take. Each saves when it changes; none needs a restart.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../api";
import { count, size as bytesWords } from "../format";
import { locale, t } from "../i18n";
import type { components } from "../schema";
import { Badge, Button, controlClass, Field, Icon, Notice, Problem, Skeleton, Switch } from "../ui";
import { aboutFields, AreaHead, asError, fieldError, Section, useEdited, useSay } from "./common";
import { LimitStepper as Stepper } from "./limits";
import { playbackQuery } from "./playback";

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
  const downloads = usePart();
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

      <Section id="downloads" title={t("playback.downloads")} saved={downloads.saved}>
        <DownloadsSpace view={view} part={downloads} />
        <Failed error={downloads.error} />
      </Section>
    </>
  );
}

/** What converted downloads wait in, before their devices collect them: 50 GB until changed. */
const BUDGET_DEFAULT_GB = 50;

/** A number as typed in the reader's own way: "1,000" is a thousand in English, "1,5" one and a half in German. NaN where it isn't one. */
export function typedNumber(text: string): number {
  const parts = new Intl.NumberFormat(locale()).formatToParts(12345.6);
  const group = parts.find((p) => p.type === "group")?.value ?? ",";
  const decimal = parts.find((p) => p.type === "decimal")?.value ?? ".";
  const plain = text.replace(/\s/g, "").replaceAll(group, "").replace(decimal, ".");
  return plain ? Number(plain) : Number.NaN;
}

/** A number as the reader writes it, with no grouping, so `typedNumber` reads it back the same. */
export const writtenNumber = (n: number) =>
  new Intl.NumberFormat(locale(), { useGrouping: false, maximumFractionDigits: 3 }).format(n);

/**
 * The space for converted downloads: a number and its unit, GB or TB
 * (decimal), kept in whole gigabytes as the server keeps them, saved as
 * it's left; what's in use now under it, a caution where it's past the
 * space; and the default, once changed.
 */
function DownloadsSpace({ view, part }: { view: View; part: ReturnType<typeof usePart> }) {
  const { t } = useTranslation("settings");
  const gb = view.conversions_budget_gb;
  const [unit, setUnit] = useState<"GB" | "TB">(gb >= 1000 && gb % 1000 === 0 ? "TB" : "GB");
  const shown = (n: number, as: "GB" | "TB") => writtenNumber(as === "TB" ? n / 1000 : n);
  const [text, setText] = useEdited(shown(gb, unit));
  const [wrong, setWrong] = useState<string | null>(null);
  const most = view.conversions_budget_at_most_gb;
  /** What's typed, in GB: NaN where it isn't a number. */
  const typedGb = () => {
    const n = typedNumber(text);
    return unit === "TB" ? n * 1000 : n;
  };
  const commit = () => {
    const next = Math.round(typedGb());
    if (!text.trim() || !Number.isFinite(next) || next < 1 || next > most) {
      setWrong(t("playback.spaceRange", { most: bytesWords(most * 1e9) }));
      return;
    }
    setWrong(null);
    if (next !== gb) part.change({ conversions_budget_gb: next });
  };
  const used = view.conversions_in_use_bytes;
  const over = used != null && used > gb * 1e9;
  return (
    <>
      <div className="flex max-w-[16rem] items-end gap-2">
        <Field
          label={t("playback.space")}
          className="flex-1"
          inputMode="decimal"
          value={text}
          error={wrong ?? fieldError(part.error, "conversions_budget_gb")}
          onChange={(event) => setText(event.target.value)}
          onBlur={commit}
          onKeyDown={(event) => {
            if (event.key === "Enter") commit();
          }}
        />
        <select
          aria-label={t("playback.spaceUnit")}
          className={`${controlClass} w-24 shrink-0`}
          value={unit}
          onChange={(event) => {
            // The same space in the other unit; nothing's saved.
            const next = event.target.value as "GB" | "TB";
            const inGb = Number.isFinite(typedGb()) ? typedGb() : gb;
            setUnit(next);
            setText(shown(Math.round(inGb), next));
          }}
        >
          <option value="GB">{t("playback.gb")}</option>
          <option value="TB">{t("playback.tb")}</option>
        </select>
      </div>
      <p className="text-sm text-muted">{t("playback.spaceHint")}</p>
      {used != null && (
        <p className={over ? "flex items-start gap-2 text-sm text-caution" : "text-sm text-ink-soft tabular-nums"}>
          {over ? (
            <>
              <Icon name="alert" className="mt-0.5 size-4 shrink-0" />
              <span>{t("playback.inUseOver", { used: bytesWords(used) })}</span>
            </>
          ) : (
            <span>
              <strong className="text-ink">{bytesWords(used)}</strong> {t("playback.inUse")}
            </span>
          )}
        </p>
      )}
      <div className="flex flex-wrap gap-3">
        <Link
          to="/activity/downloads"
          className="min-h-11 content-center text-sm font-semibold text-primary-strong underline"
        >
          {t("playback.seeQueue")}
        </Link>
        {gb !== BUDGET_DEFAULT_GB && (
          <Button
            kind="quiet"
            onClick={() => {
              setWrong(null);
              part.change({ conversions_budget_gb: null }, t("playback.spaceDefaultSaid"));
            }}
          >
            {t("playback.spaceDefault", { size: bytesWords(BUDGET_DEFAULT_GB * 1e9) })}
          </Button>
        )}
      </div>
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
