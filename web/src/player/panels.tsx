// The player's menus (DESIGN.md#the-players-controls): panels on
// night-raised whose rows drill into views (Quality, Speed, Subtitle
// style, Subtitle timing) and back; choices are radio rows with a check.
// On phones each is a sheet from the bottom, with Done.
import { useEffect, useRef, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { clock, count, decimal, rangeName, resolution } from "../format";
import { i18n } from "../i18n";
import { qualityLabel, type QualityName } from "../quality";
import type { components } from "../schema";
import { BareRadio } from "../ui";
import { markOpened } from "../ui/modal";
import { PIcon } from "./icons";
import { chapterAt, type Chapter } from "./markers";
import { offsetLabel, speedLabel, SPEEDS, SUB_BACKS, SUB_COLORS, SUB_SIZES, type SubtitleStyle } from "./prefs";
import { reasonWords } from "./problems";
import { modeWords, outWords, playingWords, playsAs } from "./playbackWords";

type Decision = components["schemas"]["Decision"];
type CopyInfo = components["schemas"]["CopyInfo"];

export type PanelName = "tracks" | "settings" | "cast";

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
      <BareRadio name={props.name} checked={props.checked} disabled={props.disabled} onChange={props.onChoose} />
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
        <h2>{props.title}</h2>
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
      <h2>{props.title}</h2>
    </div>
  );
}

/** A panel showing one of its views, focus on its choice as a view opens. */
function Panel(props: { id: string; label: string; view: string; wide?: boolean; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    const panel = ref.current;
    if (!panel) return;
    markOpened(panel);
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
  /** A line under the tracks: offline, that only those downloaded are there. */
  note?: string;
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
      {props.note && <p className="p-hint">{props.note}</p>}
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

/** Settings' Playback speed: the speeds as radio rows. */
function SpeedView(props: {
  onView: (view: string) => void;
  onClose: () => void;
  rate: number;
  onRate: (rate: number) => void;
}) {
  const { t } = useTranslation("player");
  return (
    <>
      <Head
        title={t("panels.speed")}
        back={t("panels.backToSettings")}
        onBack={() => props.onView("main")}
        onDone={props.onClose}
      />
      <fieldset className="p-list">
        <legend className="sr-only">{t("panels.speed")}</legend>
        {SPEEDS.map((rate) => (
          <Option key={rate} name="p-speed" checked={props.rate === rate} onChoose={() => props.onRate(rate)}>
            {speedLabel(rate)}
          </Option>
        ))}
      </fieldset>
    </>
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
  onRate?: (rate: number) => void;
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
        {props.onRate && (
          <Row value={speedLabel(props.rate)} onOpen={() => props.onView("speed")}>
            {t("panels.speed")}
          </Row>
        )}
        {props.chapters.length > 0 && (
          <Row value={here?.name} onOpen={() => props.onView("chapters")}>
            {t("panels.chapters")}
          </Row>
        )}
        <Row icon="info" value={modeWords(props.decision) || t("panels.details")} onOpen={props.onDetails}>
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
        <legend className="sr-only">{t("panels.quality")}</legend>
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
  const speedView = props.onRate && <SpeedView {...props} onRate={props.onRate} />;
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

/**
 * Settings for a download played offline (DESIGN.md#downloads): speed as
 * online; Quality a fact, as downloaded, with no way in; no
 * How it plays, which is the server's to say.
 */
export function OfflineSettingsPanel(props: {
  view: string;
  onView: (view: string) => void;
  onClose: () => void;
  /** The size it was downloaded at ("720p"). */
  size: string;
  rate: number;
  onRate: (rate: number) => void;
  /** Streams it instead: offered while Bosh answers. */
  onStream?: () => void;
}) {
  const { t } = useTranslation("player");
  const main = (
    <>
      <Head title={t("panels.settings")} onBack={() => props.onView("main")} onDone={props.onClose} />
      <div className="p-rows">
        <p className="p-row p-fact">
          {t("panels.quality")}
          <span className="p-value">{t("panels.asDownloaded", { size: props.size })}</span>
        </p>
        <Row value={speedLabel(props.rate)} onOpen={() => props.onView("speed")}>
          {t("panels.speed")}
        </Row>
        {props.onStream && (
          <button type="button" className="p-row" onClick={props.onStream}>
            {t("panels.streamInstead")}
          </button>
        )}
      </div>
    </>
  );
  const speedView = <SpeedView {...props} />;
  return (
    <Panel id="p-settings" label={t("panels.settings")} view={props.view}>
      {props.view === "speed" ? speedView : main}
    </Panel>
  );
}

/** How it plays (specs/web.md#the-player): for the curious, and for troubleshooting. */
export function Details(props: {
  decision: Decision;
  copy: CopyInfo | undefined;
  /** What goes in: the copy's picture, or of several parts that of the one playing. */
  picture: Pick<CopyInfo, "width" | "height" | "dynamic_range"> | undefined;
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
  // Focus goes in as it opens (Player gives it back as it closes): a remote
  // reads down from here. Drawn afresh as a stream is asked for again, it takes
  // no focus from a control in use.
  const close = useRef<HTMLButtonElement>(null);
  useEffect(() => {
    const at = document.activeElement;
    if (!at || at.matches("body, section.player, [aria-controls=p-details]"))
      close.current?.focus({ preventScroll: true });
  }, []);
  const method = playsAs(decision);
  const { picture: into } = props;
  const picture = into
    ? [
        into.width && into.height ? `${into.width}×${into.height}` : null,
        into.dynamic_range ? rangeName(into.dynamic_range) : null,
      ]
        .filter(Boolean)
        .join(" · ")
    : "";
  const delivery = decision.subtitles?.delivery;
  const out = outWords(decision);
  const rows: [string, string, string][] = [
    [t("details.video"), picture || "—", out.video],
    [t("details.audio"), props.audio ?? "—", out.audio],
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
        <h2 id="p-details-title">{t("panels.howItPlays")}</h2>
        <button ref={close} type="button" className="p-button" aria-label={t("details.close")} onClick={props.onClose}>
          <PIcon name="close" />
        </button>
      </div>
      <section>
        <h3>{t("details.why")}</h3>
        <ul className="p-why">
          {/* A way of playing this client doesn't name: none. */}
          {method === "transcode" && decision.output?.audio && !decision.output.audio.copied ? (
            <li>{t("details.methods.transcodeAudio")}</li>
          ) : (
            i18n.exists(`player:details.methods.${method}`) && (
              <li>{t(`details.methods.${method}` as "details.methods.direct")}</li>
            )
          )}
          {method === "transcode" && decision.method !== "transcode" && <li>{t("details.fellBack")}</li>}
          {reasonWords(decision.reasons).map((said) => (
            <li key={said}>{said}</li>
          ))}
        </ul>
      </section>
      <section>
        <h3>{t("details.inAndOut")}</h3>
        <table className="p-io">
          <thead>
            <tr>
              <th scope="col">
                <span className="sr-only">{t("details.stream")}</span>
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
        <h3>{t("details.theCopy")}</h3>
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
        <h3>{t("panels.quality")}</h3>
        <dl className="p-facts">
          <div>
            <dt>{t("details.chosen")}</dt>
            <dd>{named(decision.original_only ? "original" : quality.chosen)}</dd>
          </div>
          <div>
            <dt>{t("details.playing")}</dt>
            <dd>{playingWords(quality.playing, named(quality.playing), decision)}</dd>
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
        <h3>{t("details.rightNow")}</h3>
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
