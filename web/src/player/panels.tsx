// The player's menus (DESIGN.md#the-players-controls): panels on
// night-raised whose rows drill into views (Quality, Speed, Subtitle
// style, Subtitle timing) and back; choices are radio rows with a check.
// On phones each is a sheet from the bottom, with Done.
import { useEffect, useRef, type ReactNode } from "react";
import { clock, resolution } from "../format";
import { qualityLabel, type QualityName } from "../quality";
import type { components } from "../schema";
import { PIcon } from "./icons";
import { chapterAt, type Chapter } from "./markers";
import {
  offsetLabel,
  speedLabel,
  SPEEDS,
  SUB_BACKS,
  SUB_COLORS,
  SUB_SIZES,
  type SubtitleStyle,
} from "./prefs";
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
      <input type="radio" name={props.name} checked={props.checked} disabled={props.disabled} onChange={props.onChoose} />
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
  if (!props.back) {
    return (
      <div className="p-view-head p-sheet-head">
        <h3>{props.title}</h3>
        <button type="button" className="p-quiet p-done" onClick={props.onDone}>
          Done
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
    const target = panel.querySelector<HTMLElement>("input:checked") ?? panel.querySelector<HTMLElement>("button, input");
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
  const main = (
    <>
      <Head title="Audio and subtitles" onBack={() => props.onView("main")} onDone={props.onClose} />
      <div className="p-columns">
        <fieldset className="p-list">
          <legend>Audio</legend>
          {props.audio.length === 0 && <p className="p-hint">The file's own audio. Its tracks aren't known yet.</p>}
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
          <legend>Subtitles</legend>
          <Option name="p-sub" checked={props.subtitlesShown === null} disabled={props.changing} onChoose={() => props.onSubtitles(null)}>
            Off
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
        <Row value={`${style.size}, ${style.color.toLowerCase()}`} onOpen={() => props.onView("style")}>
          Subtitle style
        </Row>
        {props.timing && (
          <Row value={offsetLabel(props.offset)} onOpen={() => props.onView("timing")}>
            Subtitle timing
          </Row>
        )}
      </div>
    </>
  );
  const styleView = (
    <>
      <Head title="Subtitle style" back="Back to audio and subtitles" onBack={() => props.onView("main")} onDone={props.onClose} />
      <p className="p-sample" data-back={style.back}>
        <span className="p-cue-look" data-size={style.size} data-color={style.color} data-back={style.back}>
          The quick brown fox, as subtitles will look.
        </span>
      </p>
      <fieldset className="p-list p-inline">
        <legend>Size</legend>
        {SUB_SIZES.map((size) => (
          <Option key={size} name="p-sub-size" checked={style.size === size} onChoose={() => props.onStyle({ ...style, size })}>
            {size}
          </Option>
        ))}
      </fieldset>
      <fieldset className="p-list p-inline">
        <legend>Color</legend>
        {SUB_COLORS.map((color) => (
          <Option key={color} name="p-sub-color" checked={style.color === color} onChoose={() => props.onStyle({ ...style, color })}>
            <i className="p-swatch" data-color={color} />
            {color}
          </Option>
        ))}
      </fieldset>
      <fieldset className="p-list p-inline">
        <legend>Background</legend>
        {SUB_BACKS.map((back) => (
          <Option key={back} name="p-sub-back" checked={style.back === back} onChoose={() => props.onStyle({ ...style, back })}>
            {back}
          </Option>
        ))}
      </fieldset>
    </>
  );
  const timingView = (
    <>
      <Head title="Subtitle timing" back="Back to audio and subtitles" onBack={() => props.onView("main")} onDone={props.onClose} />
      <p className="p-hint">If subtitles show before the line is spoken, make them later; if after, earlier.</p>
      <div className="p-stepper">
        <button
          type="button"
          className="p-button"
          aria-label="Subtitles 0.5 seconds earlier"
          onClick={() => props.onOffset(Math.max(-600, +(props.offset - 0.5).toFixed(1)))}
        >
          <PIcon name="minus" />
        </button>
        <output className="p-offset" aria-live="polite">
          {offsetLabel(props.offset, "0.0 s")}
        </output>
        <button
          type="button"
          className="p-button"
          aria-label="Subtitles 0.5 seconds later"
          onClick={() => props.onOffset(Math.min(600, +(props.offset + 0.5).toFixed(1)))}
        >
          <PIcon name="plus" />
        </button>
      </div>
      <button type="button" className="p-quiet p-reset" onClick={() => props.onOffset(0)}>
        Reset to the file's timing
      </button>
    </>
  );
  return (
    <Panel id="p-tracks" label="Audio and subtitles" view={props.view}>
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
  const { quality, original_only } = props.decision;
  const playing = quality.playing === "original" ? "Original" : qualityLabel(quality.playing, quality.offered);
  const chosen: QualityName = original_only ? "original" : quality.chosen;
  const value = chosen === "auto" ? `Automatic · ${playing}` : chosen === "original" ? "Original" : qualityLabel(chosen, quality.offered);
  const size = props.copy ? resolution(props.copy.width, props.copy.height) : null;
  const here = chapterAt(props.chapters, props.time);
  const main = (
    <>
      <Head title="Settings" onBack={() => props.onView("main")} onDone={props.onClose} />
      <div className="p-rows">
        <Row value={value} onOpen={() => props.onView("quality")}>
          Quality
        </Row>
        <Row value={speedLabel(props.rate)} onOpen={() => props.onView("speed")}>
          Playback speed
        </Row>
        {props.chapters.length > 0 && (
          <Row value={here?.name} onOpen={() => props.onView("chapters")}>
            Chapters
          </Row>
        )}
        <Row icon="info" value="Details" onOpen={props.onDetails}>
          How it plays
        </Row>
      </div>
    </>
  );
  const qualityView = (
    <>
      <Head title="Quality" back="Back to settings" onBack={() => props.onView("main")} onDone={props.onClose} />
      <fieldset className="p-list">
        <legend className="p-sr">Quality</legend>
        <Option
          name="p-quality"
          checked={chosen === "original"}
          disabled={props.changing}
          onChoose={() => props.onQuality("original")}
          hint={size ? `The file as it is · ${size}` : "The file as it is"}
        >
          Original
        </Option>
        {!original_only && (
          <Option
            name="p-quality"
            checked={chosen === "auto"}
            disabled={props.changing}
            onChoose={() => props.onQuality("auto")}
            hint="Adjusts to conditions"
          >
            {chosen === "auto" ? `Automatic · ${playing}` : "Automatic"}
          </Option>
        )}
        {!original_only &&
          quality.offered.map((o) => (
            <Option key={o.id} name="p-quality" checked={chosen === o.id} disabled={props.changing} onChoose={() => props.onQuality(o.id)}>
              {qualityLabel(o.id, quality.offered)}
            </Option>
          ))}
      </fieldset>
      <p className="p-hint">
        {original_only
          ? "This server doesn't convert video, so the Original alone plays."
          : "Only the qualities that make this copy smaller are offered."}
      </p>
    </>
  );
  const speedView = (
    <>
      <Head title="Playback speed" back="Back to settings" onBack={() => props.onView("main")} onDone={props.onClose} />
      <fieldset className="p-list">
        <legend className="p-sr">Playback speed</legend>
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
      <Head title="Chapters" back="Back to settings" onBack={() => props.onView("main")} onDone={props.onClose} />
      <ol className="p-chapters">
        {props.chapters.map((chapter) => (
          <li key={chapter.start_ms}>
            <button type="button" className="p-chapter" aria-current={chapter === here || undefined} onClick={() => props.onChapter(chapter)}>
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
    <Panel id="p-settings" label="Settings" view={props.view}>
      {views[props.view] ?? main}
    </Panel>
  );
}

const methods: Record<Decision["method"], string> = {
  direct: "Plays as it is.",
  remux: "Streams the file's video and audio as they are.",
  audio: "Streams the video as it is, with the audio converted.",
  transcode: "Streams the video converted.",
};

const ranges: Record<string, string> = { sdr: "SDR", hdr10: "HDR10", hdr10plus: "HDR10+", hlg: "HLG", dolby_vision: "Dolby Vision" };

/** How it plays (specs/web.md#the-player): for the curious, and for troubleshooting. */
export function Details(props: {
  decision: Decision;
  copy: CopyInfo | undefined;
  audio: string | null;
  subtitles: string | null;
  /** Automatic's last step down, as it was said. */
  lastStep: string | null;
  loadedAhead: number | null;
  waiting: boolean;
  frames: { total: number; dropped: number } | null;
  onClose: () => void;
}) {
  const { decision, copy } = props;
  const convertsVideo = decision.method === "transcode";
  const convertsAudio = decision.method === "transcode" || decision.method === "audio";
  const picture = copy
    ? [copy.width && copy.height ? `${copy.width}×${copy.height}` : null, copy.dynamic_range ? (ranges[copy.dynamic_range] ?? copy.dynamic_range) : null]
        .filter(Boolean)
        .join(" · ")
    : "";
  const delivery = decision.subtitles?.delivery;
  const rows: [string, string, string][] = [
    ["Video", picture || "—", convertsVideo ? "Converted" : "As it is"],
    ["Audio", props.audio ?? "—", convertsAudio ? "Converted" : "As it is"],
    [
      "Subtitles",
      props.subtitles ?? "Off",
      !props.subtitles
        ? "—"
        : delivery === "beside"
          ? "WebVTT, beside the stream, drawn by the player"
          : delivery === "burned"
            ? "Drawn into the video"
            : "In the stream",
    ],
    ["Container", "—", decision.method === "direct" ? "As it is, by byte ranges" : "HLS"],
  ];
  const { quality } = decision;
  const named = (q: QualityName) => (q === "original" ? "Original" : q === "auto" ? "Automatic" : qualityLabel(q, quality.offered));
  return (
    <aside className="p-details" aria-labelledby="p-details-title">
      <div className="p-view-head">
        <h3 id="p-details-title">How it plays</h3>
        <button type="button" className="p-button" aria-label="Close details" onClick={props.onClose}>
          <PIcon name="close" />
        </button>
      </div>
      <section>
        <h4>Why</h4>
        <ul className="p-why">
          <li>{methods[decision.method]}</li>
          {decision.reasons.map((reason) => (
            <li key={reason}>{reasonWords[reason] ?? reason}</li>
          ))}
        </ul>
      </section>
      <section>
        <h4>What goes in and comes out</h4>
        <table className="p-io">
          <thead>
            <tr>
              <th scope="col">
                <span className="p-sr">Stream</span>
              </th>
              <th scope="col">In</th>
              <th scope="col">Out</th>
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
        <h4>The copy</h4>
        <dl className="p-facts">
          <div>
            <dt>Copy</dt>
            <dd>
              {[resolution(copy?.width, copy?.height), copy?.dynamic_range ? (ranges[copy.dynamic_range] ?? copy.dynamic_range) : null, copy?.edition]
                .filter(Boolean)
                .join(" · ") || "—"}
            </dd>
          </div>
          <div>
            <dt>From</dt>
            <dd>This server</dd>
          </div>
        </dl>
      </section>
      <section>
        <h4>Quality</h4>
        <dl className="p-facts">
          <div>
            <dt>Chosen</dt>
            <dd>{named(decision.original_only ? "original" : quality.chosen)}</dd>
          </div>
          <div>
            <dt>Playing</dt>
            <dd>{named(quality.playing)}</dd>
          </div>
          {quality.chosen === "auto" && !decision.original_only && (
            <div>
              <dt>Last step</dt>
              <dd>{props.lastStep ?? "None yet. Automatic plays the original while it plays well."}</dd>
            </div>
          )}
        </dl>
      </section>
      <section>
        <h4>Right now</h4>
        <dl className="p-facts">
          <div>
            <dt>Loaded</dt>
            <dd>
              {props.waiting
                ? "Waiting for data"
                : props.loadedAhead === null
                  ? "—"
                  : `${Math.max(0, Math.round(props.loadedAhead / 1000))} s ahead`}
            </dd>
          </div>
          {props.frames && (
            <div>
              <dt>Dropped frames</dt>
              <dd>
                {props.frames.dropped.toLocaleString("en")} of {props.frames.total.toLocaleString("en")}
              </dd>
            </div>
          )}
        </dl>
      </section>
    </aside>
  );
}
