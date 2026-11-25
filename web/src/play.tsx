// Play, one button everywhere a title has one (DESIGN.md#hero-and-banner):
// the verb alone ("Play", "Resume"), split with its ▾ holding the other ways
// to play it just this time (From the start), and the place hanging from
// it: a bar and the time left. Casting adds its devices here later.
import { useRef, useState } from "react";
import { useNavigate } from "react-router";
import { timeLeft } from "./format";
import { PlayMark, share } from "./browse";
import { Icon, Menu } from "./ui";

/** What the player is asked to play: from where, which copy, which audio and subtitles (null: none). */
export interface PlayChoice {
  title: string;
  /** Left out, the resume point. */
  start_ms?: number;
  copy?: string;
  audio?: number;
  subtitles?: number | null;
}

/** The address and state that open the player on `work`. */
export function usePlay(work: string) {
  const navigate = useNavigate();
  return (choice: PlayChoice) => navigate(`/play/${work}`, { state: choice });
}

export function PlayButton(props: {
  work: string;
  title: string;
  resume?: { position_ms: number; duration_ms?: number | null } | null;
  /** Whether a copy plays now; else Play says why and stays focusable. */
  available: boolean;
  /** On art (the hero, a banner) or on paper. */
  onArt?: boolean;
  /** What the page chose to play: copy, audio, subtitles. */
  choice?: Omit<PlayChoice, "title" | "start_ms">;
}) {
  const play = usePlay(props.work);
  const [open, setOpen] = useState(false);
  const more = useRef<HTMLButtonElement>(null);
  const resume = props.resume;
  const place = share(resume);
  const verb = resume ? "Resume" : "Play";
  const start = (start_ms?: number) => {
    if (!props.available) return;
    play({ title: props.title, ...props.choice, ...(start_ms === undefined ? {} : { start_ms }) });
  };
  return (
    <div className={props.onArt ? "play-group on-art" : "play-group"}>
      <span className="split-play">
        <button
          type="button"
          className="action"
          aria-disabled={!props.available || undefined}
          aria-describedby={props.available ? undefined : `${props.work}-unavailable`}
          // Resume plays from the place; Play from the start.
          onClick={() => start(resume ? undefined : 0)}
        >
          <PlayMark />
          {verb}
        </button>
        <button
          ref={more}
          type="button"
          className="action play-where"
          aria-label="More ways to play"
          title="More ways to play"
          aria-expanded={open}
          aria-disabled={!props.available || undefined}
          onClick={() => props.available && setOpen(!open)}
        >
          <Icon name="down" />
        </button>
      </span>
      <Menu label="More ways to play" title="More ways to play" open={open} onClose={() => setOpen(false)} trigger={more} className="more-menu">
        <p className="menu-head">Just this time</p>
        <button
          type="button"
          onClick={() => {
            setOpen(false);
            start(0);
          }}
        >
          <Icon name="restart" />
          <span>
            From the start
            <small>Here, in this browser</small>
          </span>
        </button>
        {resume && (
          <button
            type="button"
            onClick={() => {
              setOpen(false);
              start(undefined);
            }}
          >
            <Icon name="right" />
            <span>
              Resume here
              <small>In this browser</small>
            </span>
          </button>
        )}
      </Menu>
      {resume && place !== null && resume.duration_ms ? (
        <p className="play-place">
          <progress max={1} value={place} aria-label="Playback progress" />
          <span>{timeLeft(resume.position_ms, resume.duration_ms)}</span>
        </p>
      ) : null}
      {!props.available && (
        <p className="play-place" id={`${props.work}-unavailable`}>
          No copy of it can be reached now.
        </p>
      )}
    </div>
  );
}
