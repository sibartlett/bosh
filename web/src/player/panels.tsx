// The player's menus (DESIGN.md#the-players-controls): panels on
// night-raised whose rows drill into views (Quality, Speed, Subtitle
// style, Subtitle timing) and back; choices are radio rows with a check.
// On phones each is a sheet from the bottom, with Done.
import { useEffect, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { channels, clock, count, decimal, resolution } from "../format";
import { i18n, t as say } from "../i18n";
import { qualityLabel, type QualityName } from "../quality";
import type { components } from "../schema";
import { PIcon } from "./icons";
import { chapterAt, type Chapter } from "./markers";
import { offsetLabel, speedLabel, SPEEDS, SUB_BACKS, SUB_COLORS, SUB_SIZES, type SubtitleStyle } from "./prefs";
import { reasonWords } from "./problems";

type Decision = components["schemas"]["Decision"];
type CopyInfo = components["schemas"]["CopyInfo"];

export type PanelName = "tracks" | "settings";

/** A choice in a list: a radio row with a check. */
function Option(props: {
  name: string;
  checked: boolean;
  disabled?: boolean;
  onChoose: () => void;
  hint?: ReactNode;
  children: ReactNode;
}) {
  return (
    <label className="p-option">
      <input
        type="radio"
        name={props.name}
        checked={props.checked}
        disabled={props.disabled}
        onChange={props.onChoose}
      />
      <span className="p-option-mark">
        <PIcon name="check" />
      </span>
      <span>
        {props.children}
        {props.hint && <small>{props.hint}</small>}
      </span>
    </label>
  );
}

/** A row that drills into a view, with what's chosen there. */
function Row(props: { value?: string; onOpen: () => void; icon?: "info"; children: ReactNode }) {
  return (
    <button type="button" className="p-row" onClick={props.onOpen}>
      {props.icon && <PIcon name={props.icon} />}
      {props.children}
      {props.value && <span className="p-value">{props.value}</span>}
      {!props.icon && <PIcon name="right" />}
    </button>
  );
}

/** A view's heading: back to the panel's first view, or, there, Done (on phones). */
function Head(props: { title: string; back?: string; onBack: () => void; onDone: () => void }) {
  const { t } = useTranslation("player");
  if (!props.back) {
    return (
      <div className="p-view-head p-sheet-head">
        <h3>{props.title}</h3>
        <button type="button" className="p-quiet p-done" onClick={props.onDone}>
          {t("panels.done")}
        </button>
      </div>
    );
  }
  return (
    <div className="p-view-head">
      <button type="button" className="p-button" aria-label={props.back} onClick={props.onBack}>
        <PIcon name="left" />
      </button>
      <h3>{props.title}</h3>
    </div>
  );
}

/** A panel showing one of its views, focus on its choice as a view opens. */
function Panel(props: { id: string; label: string; view: string; wide?: boolean; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const panel = ref.current;
    if (!panel) return;
    const target =
      panel.querySelector<HTMLElement>("input:checked") ?? panel.querySelector<HTMLElement>("button, input");
    target?.focus({ preventScroll: true });
  }, [props.view]);
  return (
    <div ref={ref} className="p-panel" id={props.id} role="dialog" aria-label={props.label} data-view={props.view}>
      {props.children}
    </div>
  );
}

export interface Track {
  id: number;
  label: string;
}

export function TracksPanel(props: {
  view: string;
  onView: (view: string) => void;
  onClose: () => void;
  audio: Track[];
  audioPlaying: number | null;
  onAudio: (track: number) => void;
  subtitles: Track[];
  subtitlesShown: number | null;
  onSubtitles: (track: number | null) => void;
  /** A change of stream is under way: the choices wait for it. */
  changing: boolean;
  style: SubtitleStyle;
  onStyle: (style: SubtitleStyle) => void;
  /** The text's timing can be moved: it's drawn by the player. */
  timing: boolean;
  offset: number;
  onOffset: (seconds: number) => void;
}) {
  const { style } = props;
  const { t } = useTranslation("player");
  const named = (value: string) => t(`subtitleStyle.${value as (typeof SUB_SIZES)[number]}`);
  const main = (
    <>
      <Head title={t("panels.tracks")} onBack={() => props.onView("main")} onDone={props.onClose} />
      <div className="p-columns">
        <fieldset className="p-list">
          <legend>{t("panels.audio")}</legend>
          {props.audio.length === 0 && <p className="p-hint">{t("panels.audioUnknown")}</p>}
          {props.audio.map((track) => (
            <Option
              key={track.id}
              name="p-audio"
              checked={track.id === props.audioPlaying}
              disabled={props.changing}
              onChoose={() => props.onAudio(track.id)}
            >
              {track.label}
            </Option>
          ))}
        </fieldset>
        <fieldset className="p-list">
          <legend>{t("panels.subtitles")}</legend>
          <Option
            name="p-sub"
            checked={props.subtitlesShown === null}
            disabled={props.changing}
            onChoose={() => props.onSubtitles(null)}
          >
            {t("panels.off")}
          </Option>
          {props.subtitles.map((track) => (
            <Option
              key={track.id}
              name="p-sub"
              checked={track.id === props.subtitlesShown}
              disabled={props.changing}
              onChoose={() => props.onSubtitles(track.id)}
            >
              {track.label}
            </Option>
          ))}
        </fieldset>
      </div>
      <div className="p-rows">
        <Row
          value={t(`panels.styleValue.${style.color}`, { size: named(style.size) })}
          onOpen={() => props.onView("style")}
        >
          {t("panels.style")}
        </Row>
        {props.timing && (
          <Row value={offsetLabel(props.offset)} onOpen={() => props.onView("timing")}>
            {t("panels.timing")}
          </Row>
        )}
      </div>
    </>
  );
  const styleView = (
    <>
      <Head
        title={t("panels.style")}
        back={t("panels.backToTracks")}
        onBack={() => props.onView("main")}
        onDone={props.onClose}
      />
      <p className="p-sample" data-back={style.back}>
        <span className="p-cue-look" data-size={style.size} data-color={style.color} data-back={style.back}>
          {t("panels.sample")}
        </span>
      </p>
      <fieldset className="p-list p-inline">
        <legend>{t("panels.size")}</legend>
        {SUB_SIZES.map((size) => (
          <Option
            key={size}
            name="p-sub-size"
            checked={style.size === size}
            onChoose={() => props.onStyle({ ...style, size })}
          >
            {named(size)}
          </Option>
        ))}
      </fieldset>
      <fieldset className="p-list p-inline">
        <legend>{t("panels.color")}</legend>
        {SUB_COLORS.map((color) => (
          <Option
            key={color}
            name="p-sub-color"
            checked={style.color === color}
            onChoose={() => props.onStyle({ ...style, color })}
          >
            <i className="p-swatch" data-color={color} />
            {named(color)}
          </Option>
        ))}
      </fieldset>
      <fieldset className="p-list p-inline">
        <legend>{t("panels.background")}</legend>
        {SUB_BACKS.map((back) => (
          <Option
            key={back}
            name="p-sub-back"
            checked={style.back === back}
            onChoose={() => props.onStyle({ ...style, back })}
          >
            {named(back)}
          </Option>
        ))}
      </fieldset>
    </>
  );
  const timingView = (
    <>
      <Head
        title={t("panels.timing")}
        back={t("panels.backToTracks")}
        onBack={() => props.onView("main")}
        onDone={props.onClose}
      />
      <p className="p-hint">{t("panels.timingHint")}</p>
      <div className="p-stepper">
        <button
          type="button"
          className="p-button"
          aria-label={t("panels.earlier")}
          onClick={() => props.onOffset(Math.max(-600, +(props.offset - 0.5).toFixed(1)))}
        >
          <PIcon name="minus" />
        </button>
        <output className="p-offset" aria-live="polite">
          {offsetLabel(props.offset, t("offset.seconds", { n: decimal(0, 1) }))}
        </output>
        <button
          type="button"
          className="p-button"
          aria-label={t("panels.later")}
          onClick={() => props.onOffset(Math.min(600, +(props.offset + 0.5).toFixed(1)))}
        >
          <PIcon name="plus" />
        </button>
      </div>
      <button type="button" className="p-quiet p-reset" onClick={() => props.onOffset(0)}>
        {t("panels.resetTiming")}
      </button>
    </>
  );
  return (
    <Panel id="p-tracks" label={t("panels.tracks")} view={props.view}>
      {props.view === "style" ? styleView : props.view === "timing" && props.timing ? timingView : main}
    </Panel>
  );
}

export function SettingsPanel(props: {
  view: string;
  onView: (view: string) => void;
  onClose: () => void;
  decision: Decision;
  copy: CopyInfo | undefined;
  changing: boolean;
  onQuality: (quality: QualityName) => void;
  rate: number;
  onRate: (rate: number) => void;
  chapters: Chapter[];
  time: number;
  onChapter: (chapter: Chapter) => void;
  onDetails: () => void;
}) {
  const { t } = useTranslation(["player", "common"]);
  const { quality, original_only } = props.decision;
  const playing =
    quality.playing === "original" ? t("common:quality.original") : qualityLabel(quality.playing, quality.offered);
  const chosen: QualityName = original_only ? "original" : quality.chosen;
  const value =
    chosen === "auto"
      ? t("panels.automaticPlaying", { playing })
      : chosen === "original"
        ? t("common:quality.original")
        : qualityLabel(chosen, quality.offered);
  const size = props.copy ? resolution(props.copy.width, props.copy.height) : null;
  const here = chapterAt(props.chapters, props.time);
  const main = (
    <>
      <Head title={t("panels.settings")} onBack={() => props.onView("main")} onDone={props.onClose} />
      <div className="p-rows">
        <Row value={value} onOpen={() => props.onView("quality")}>
          {t("panels.quality")}
        </Row>
        <Row value={speedLabel(props.rate)} onOpen={() => props.onView("speed")}>
          {t("panels.speed")}
        </Row>
        {props.chapters.length > 0 && (
          <Row value={here?.name} onOpen={() => props.onView("chapters")}>
            {t("panels.chapters")}
          </Row>
        )}
        <Row icon="info" value={t("panels.details")} onOpen={props.onDetails}>
          {t("panels.howItPlays")}
        </Row>
      </div>
    </>
  );
  const qualityView = (
    <>
      <Head
        title={t("panels.quality")}
        back={t("panels.backToSettings")}
        onBack={() => props.onView("main")}
        onDone={props.onClose}
      />
      <fieldset className="p-list">
        <legend className="p-sr">{t("panels.quality")}</legend>
        <Option
          name="p-quality"
          checked={chosen === "original"}
          disabled={props.changing}
          onChoose={() => props.onQuality("original")}
          hint={size ? t("panels.asItIsSize", { size }) : t("panels.asItIsFile")}
        >
          {t("common:quality.original")}
        </Option>
        {!original_only && (
          <Option
            name="p-quality"
            checked={chosen === "auto"}
            disabled={props.changing}
            onChoose={() => props.onQuality("auto")}
            hint={t("panels.adjusts")}
          >
            {chosen === "auto" ? t("panels.automaticPlaying", { playing }) : t("common:quality.auto")}
          </Option>
        )}
        {!original_only &&
          quality.offered.map((o) => (
            <Option
              key={o.id}
              name="p-quality"
              checked={chosen === o.id}
              disabled={props.changing}
              onChoose={() => props.onQuality(o.id)}
            >
              {qualityLabel(o.id, quality.offered)}
            </Option>
          ))}
      </fieldset>
      <p className="p-hint">{original_only ? t("panels.originalOnly") : t("panels.smallerOnly")}</p>
    </>
  );
  const speedView = (
    <>
      <Head
        title={t("panels.speed")}
        back={t("panels.backToSettings")}
        onBack={() => props.onView("main")}
        onDone={props.onClose}
      />
      <fieldset className="p-list">
        <legend className="p-sr">{t("panels.speed")}</legend>
        {SPEEDS.map((rate) => (
          <Option key={rate} name="p-speed" checked={props.rate === rate} onChoose={() => props.onRate(rate)}>
            {speedLabel(rate)}
          </Option>
        ))}
      </fieldset>
    </>
  );
  const chaptersView = (
    <>
      <Head
        title={t("panels.chapters")}
        back={t("panels.backToSettings")}
        onBack={() => props.onView("main")}
        onDone={props.onClose}
      />
      <ol className="p-chapters">
        {props.chapters.map((chapter) => (
          <li key={chapter.start_ms}>
            <button
              type="button"
              className="p-chapter"
              aria-current={chapter === here || undefined}
              onClick={() => props.onChapter(chapter)}
            >
              <span>
                <strong>{chapter.name}</strong>
                <small>{clock(chapter.start_ms)}</small>
              </span>
            </button>
          </li>
        ))}
      </ol>
    </>
  );
  const views: Record<string, ReactNode> = { quality: qualityView, speed: speedView, chapters: chaptersView };
  return (
    <Panel id="p-settings" label={t("panels.settings")} view={props.view}>
      {views[props.view] ?? main}
    </Panel>
  );
}

/** A dynamic range's name: "HDR10", "Dolby Vision"; one the client doesn't know, as the server names it. */
function rangeName(range: string): string {
  const key = `work:ranges.${range}`;
  return i18n.exists(key) ? say(key as `work:ranges.${"sdr" | "hdr10" | "hdr10plus" | "hlg" | "dolby_vision"}`) : range;
}

type Output = components["schemas"]["OutputAnswer"];

/** A codec by the name people know it by (`player:codecs`); one it doesn't name, by FFmpeg's. */
function codecName(codec: string): string {
  const key = `player:codecs.${codec}`;
  return i18n.exists(key) ? say(key as `player:codecs.${"h264"}`) : codec;
}

/** Kilobits a second as a quality says them: "12 Mbps", "11.8 Mbps". */
function mbps(kbps: number): string {
  const tenths = Math.max(0.1, Math.round(kbps / 100) / 10);
  return say("common:quality.mbps", { mbps: Number.isInteger(tenths) ? count(tenths) : decimal(tenths, 1) });
}

/** A size as the qualities name it, by its lines whichever way it stands: "1080p" for a portrait 1080×1920, "480p" for 854×480. */
function lines(width?: number | null, height?: number | null): string | null {
  if (!width || !height) return resolution(width, height);
  const [long, short] = width >= height ? [width, height] : [height, width];
  const named = resolution(long, short);
  // A wide film is shorter than its class: its lines by its width, as a 16:9 picture's.
  return named === "SD" ? `${Math.max(short, Math.round((long * 9) / 16))}p` : named;
}

/**
 * How a decision plays, by what the stream sends where the server says it:
 * a copy the transcoder fell back to converting (its keyframes not read
 * yet) converts the video though it was decided to copy it.
 */
export function playsAs(decision: Decision): string {
  const { method, output } = decision;
  // Played as it is, or a way of playing a newer server has: as it says.
  if (!output || !["remux", "audio", "transcode"].includes(method)) return method;
  if (output.video && !output.video.copied) return "transcode";
  if (output.audio && !output.audio.copied) return "audio";
  return method === "transcode" ? method : "remux";
}

/** What a stream's video, audio and container come out as, for the Out column; null where the server didn't say (an older one). */
export function outWords(decision: Decision): { video: string; audio: string; container: string } | null {
  const output: Output | null | undefined = decision.output;
  if (decision.method === "direct") {
    return {
      video: say("player:details.asItIs"),
      audio: say("player:details.asItIs"),
      container: say("player:details.byteRanges"),
    };
  }
  if (!output) return null;
  const { video, audio } = output;
  const videoWords = !video
    ? "—"
    : video.copied
      ? say("player:details.copied")
      : [
          codecName(video.codec),
          lines(video.width, video.height),
          video.kbps ? mbps(video.kbps) : null,
          video.tone_mapped ? say("player:details.toneMapped") : null,
        ]
          .filter(Boolean)
          .join(" · ");
  const audioWords = !audio
    ? "—"
    : audio.copied
      ? say("player:details.copied")
      : [codecName(audio.codec), channels(audio.channels)].filter(Boolean).join(" · ");
  return {
    video: videoWords,
    audio: audioWords,
    container: say("player:details.hls", { segments: output.segments === "fmp4" ? "fMP4" : "TS" }),
  };
}

/**
 * How it plays in a few words, for the badge in the control bar: as the
 * file is, streamed with the video copied, or with the video converted;
 * and whether the audio is converted.
 */
export function modeWords(decision: Decision): string {
  // An older server, which doesn't say what it sends, converts the audio of a conversion, as How it plays takes it.
  const audioConverted = decision.output?.audio ? !decision.output.audio.copied : decision.method !== "remux";
  switch (playsAs(decision)) {
    case "direct":
      return say("player:mode.direct");
    case "remux":
      return say("player:mode.remux");
    case "audio":
      return say("player:mode.audio");
    case "transcode":
      return audioConverted ? say("player:mode.videoAudio") : say("player:mode.video");
    default:
      // A way of playing a newer server has, this client doesn't name.
      return "";
  }
}

/** How it plays (specs/web.md#the-player): for the curious, and for troubleshooting. */
export function Details(props: {
  decision: Decision;
  copy: CopyInfo | undefined;
  audio: string | null;
  subtitles: string | null;
  /** Automatic's last step during this title, down or up, as it was said. */
  lastStep: string | null;
  loadedAhead: number | null;
  waiting: boolean;
  frames: { total: number; dropped: number } | null;
  onClose: () => void;
}) {
  const { decision, copy } = props;
  const { t } = useTranslation(["player", "common"]);
  const method = playsAs(decision);
  const convertsVideo = method === "transcode";
  const convertsAudio = method === "transcode" || method === "audio";
  const picture = copy
    ? [
        copy.width && copy.height ? `${copy.width}×${copy.height}` : null,
        copy.dynamic_range ? rangeName(copy.dynamic_range) : null,
      ]
        .filter(Boolean)
        .join(" · ")
    : "";
  const delivery = decision.subtitles?.delivery;
  const out = outWords(decision);
  const rows: [string, string, string][] = [
    [t("details.video"), picture || "—", out?.video ?? (convertsVideo ? t("details.converted") : t("details.asItIs"))],
    [
      t("details.audio"),
      props.audio ?? "—",
      out?.audio ?? (convertsAudio ? t("details.converted") : t("details.asItIs")),
    ],
    [
      t("details.subtitles"),
      props.subtitles ?? t("details.off"),
      !props.subtitles
        ? "—"
        : delivery === "beside"
          ? t("details.beside")
          : delivery === "burned"
            ? t("details.burned")
            : t("details.inStream"),
    ],
    [t("details.container"), "—", out?.container ?? (decision.method === "direct" ? t("details.byteRanges") : "HLS")],
  ];
  const { quality } = decision;
  const named = (q: QualityName) =>
    q === "original"
      ? t("common:quality.original")
      : q === "auto"
        ? t("common:quality.auto")
        : qualityLabel(q, quality.offered);
  return (
    <aside id="p-details" className="p-details" data-tv="panel" aria-labelledby="p-details-title">
      <div className="p-view-head">
        <h3 id="p-details-title">{t("panels.howItPlays")}</h3>
        <button type="button" className="p-button" aria-label={t("details.close")} onClick={props.onClose}>
          <PIcon name="close" />
        </button>
      </div>
      <section>
        <h4>{t("details.why")}</h4>
        <ul className="p-why">
          {/* A way of playing a newer server has, this client doesn't name. */}
          {method === "transcode" && decision.output?.audio && !decision.output.audio.copied ? (
            <li>{t("details.methods.transcodeAudio")}</li>
          ) : (
            i18n.exists(`player:details.methods.${method}`) && (
              <li>{t(`details.methods.${method}` as "details.methods.direct")}</li>
            )
          )}
          {method === "transcode" && decision.method !== "transcode" && <li>{t("details.fellBack")}</li>}
          {decision.reasons.map((reason) => (
            <li key={reason}>{reasonWords(reason)}</li>
          ))}
        </ul>
      </section>
      <section>
        <h4>{t("details.inAndOut")}</h4>
        <table className="p-io">
          <thead>
            <tr>
              <th scope="col">
                <span className="p-sr">{t("details.stream")}</span>
              </th>
              <th scope="col">{t("details.in")}</th>
              <th scope="col">{t("details.out")}</th>
            </tr>
          </thead>
          <tbody>
            {rows.map(([name, into, out]) => (
              <tr key={name}>
                <th scope="row">{name}</th>
                <td>{into}</td>
                <td>{out}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </section>
      <section>
        <h4>{t("details.theCopy")}</h4>
        <dl className="p-facts">
          <div>
            <dt>{t("details.copy")}</dt>
            <dd>
              {[
                resolution(copy?.width, copy?.height),
                copy?.dynamic_range ? rangeName(copy.dynamic_range) : null,
                copy?.edition,
              ]
                .filter(Boolean)
                .join(" · ") || "—"}
            </dd>
          </div>
          <div>
            <dt>{t("details.from")}</dt>
            <dd>{t("details.thisServer")}</dd>
          </div>
        </dl>
      </section>
      <section>
        <h4>{t("panels.quality")}</h4>
        <dl className="p-facts">
          <div>
            <dt>{t("details.chosen")}</dt>
            <dd>{named(decision.original_only ? "original" : quality.chosen)}</dd>
          </div>
          <div>
            <dt>{t("details.playing")}</dt>
            <dd>{named(quality.playing)}</dd>
          </div>
          {quality.chosen === "auto" && !decision.original_only && (
            <div>
              <dt>{t("details.lastStep")}</dt>
              <dd>
                {props.lastStep ??
                  (decision.reasons.includes("started_network") && quality.playing !== "original"
                    ? t("details.startedAt", { label: named(quality.playing) })
                    : t("details.noStep"))}
              </dd>
            </div>
          )}
        </dl>
      </section>
      <section>
        <h4>{t("details.rightNow")}</h4>
        <dl className="p-facts">
          <div>
            <dt>{t("details.loaded")}</dt>
            <dd>
              {props.waiting
                ? t("details.waiting")
                : props.loadedAhead === null
                  ? "—"
                  : t("details.ahead", { seconds: Math.max(0, Math.round(props.loadedAhead / 1000)) })}
            </dd>
          </div>
          {props.frames && (
            <div>
              <dt>{t("details.dropped")}</dt>
              <dd>
                {t("details.droppedOf", { dropped: count(props.frames.dropped), total: count(props.frames.total) })}
              </dd>
            </div>
          )}
        </dl>
      </section>
    </aside>
  );
}
