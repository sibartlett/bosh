// The player's cards over the picture (mockups/web/player.js, the overlay):
// the resume question, starting, why it can't play, and the end. Each
// takes the focus to its first action as it shows.
import { useEffect, useRef, type ReactNode } from "react";
import { Link } from "react-router";
import { clock, duration } from "../format";
import { PIcon } from "./icons";
import { reasonWords, type Problem } from "./problems";

function Card(props: { className?: string; role?: "status" | "alert"; focus?: boolean; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (props.focus === false) return;
    ref.current?.querySelector<HTMLElement>(".p-card-actions button, .p-card-actions a")?.focus({ preventScroll: true });
  }, []);
  return (
    <div className="p-overlay" role="group" aria-labelledby="p-overlay-title">
      <div ref={ref} className={props.className ? `p-card ${props.className}` : "p-card"} role={props.role}>
        {props.children}
      </div>
    </div>
  );
}

function Back(props: { title: string | null; onBack: () => void; cancel?: boolean }) {
  return (
    <button type="button" className="p-quiet" onClick={props.onBack}>
      <span>
        {props.cancel ? "Cancel and go back" : "Back"}
        {props.title && (
          <>
            {" to "}
            <bdi>{props.title}</bdi>
          </>
        )}
      </span>
    </button>
  );
}

/** Asked when the player opens without being told where to start: a bookmark, a reload. */
export function ResumeCard(props: { title: string | null; at: number; length: number | null; onResume: () => void; onStartOver: () => void }) {
  return (
    <Card>
      <h3 id="p-overlay-title">{props.title ? <>Resume <bdi>{props.title}</bdi>?</> : "Resume?"}</h3>
      <p>
        You stopped at {clock(props.at)}
        {props.length ? `, with ${duration(props.length - props.at)} left` : ""}.
      </p>
      <div className="p-card-actions">
        <button type="button" className="p-action" onClick={props.onResume}>
          <PIcon name="play" />
          Resume from {clock(props.at)}
        </button>
        <button type="button" className="p-quiet" onClick={props.onStartOver}>
          <PIcon name="restart" />
          Start over
        </button>
      </div>
    </Card>
  );
}

export function StartingCard(props: { title: string | null; converting: boolean; focus?: boolean; onBack: () => void }) {
  return (
    <Card className="p-starting" role="status" focus={props.focus}>
      <svg className="p-card-spinner" viewBox="0 0 48 48" aria-hidden="true">
        <circle cx="24" cy="24" r="20" />
      </svg>
      <h3 id="p-overlay-title">{props.title ? <>Starting <bdi>{props.title}</bdi></> : "Starting"}</h3>
      <p>{props.converting ? "Converting the video for this browser. This takes a few seconds." : "Asking the server how this plays here…"}</p>
      <div className="p-card-actions">
        <Back title={props.title} onBack={props.onBack} cancel />
      </div>
    </Card>
  );
}

/** What the card says for each problem: its title, its words, who can change it, and its main action. */
function words(problem: Problem, name: string, admin: boolean): { title: string; message: ReactNode; who?: ReactNode; retry?: string } {
  switch (problem.kind) {
    case "not-playable":
      return {
        title: "This can't play in this browser",
        message: (
          <>
            No copy of <bdi>{name}</bdi> plays here as it is, and none can be converted for it. Another device, such as a TV, may.
          </>
        ),
      };
    case "no-conversion":
      return {
        title: "This can't play in this browser",
        message: (
          <>
            This browser can't play the video of <bdi>{name}</bdi> as it is, and this server doesn't convert video. Another device, such as a TV,
            may.
          </>
        ),
        who: admin ? (
          <Link className="p-link" to="/settings/playback">
            Turn on video conversion in Settings → Playback
          </Link>
        ) : (
          "The person who runs this server can turn video conversion on."
        ),
      };
    case "unavailable":
      return {
        title: `${name} is unavailable`,
        message: "Every copy is in a folder the server can't reach right now. Nothing has been removed: it plays again when the folder is back.",
        retry: "Try again",
      };
    case "no-transcoder":
      return {
        title: `${name} can't start right now`,
        message: "This copy needs converting for this browser, and the transcoder isn't answering.",
        retry: "Try again",
      };
    case "limit":
      return { title: "Too many streams", message: problem.message, retry: "Try again" };
    case "other":
      return { title: "This can't play now", message: problem.message, retry: "Try again" };
  }
}

export function ErrorCard(props: { problem: Problem; title: string | null; admin: boolean; onRetry: () => void; onBack: () => void }) {
  const said = words(props.problem, props.title ?? "This", props.admin);
  const reasons = props.problem.kind === "not-playable" ? props.problem.reasons : [];
  return (
    <Card className="p-error" role="alert">
      <span className="p-error-mark">
        <PIcon name="alert" />
      </span>
      <h3 id="p-overlay-title">{said.title}</h3>
      <p>{said.message}</p>
      {reasons.length > 0 && (
        <ul>
          {reasons.map((reason) => (
            <li key={reason}>{reasonWords[reason] ?? reason}</li>
          ))}
        </ul>
      )}
      {said.who && <p className="p-who">{said.who}</p>}
      <div className="p-card-actions">
        {said.retry && (
          <button type="button" className="p-action" onClick={props.onRetry}>
            <PIcon name="retry" />
            {said.retry}
          </button>
        )}
        <Back title={props.title} onBack={props.onBack} />
      </div>
    </Card>
  );
}

/** Playing ended: played to the end, or the server ended it, or the stream kept failing. */
export function EndedCard(props: {
  why: "end" | "gone" | "failing";
  title: string | null;
  at: number;
  onAgain: () => void;
  onBack: () => void;
}) {
  if (props.why === "end") {
    return (
      <Card>
        <h3 id="p-overlay-title">{props.title ? <>You've finished <bdi>{props.title}</bdi></> : "You've finished it"}</h3>
        <div className="p-card-actions">
          <button type="button" className="p-action" onClick={props.onAgain}>
            <PIcon name="restart" />
            Play again
          </button>
          <Back title={props.title} onBack={props.onBack} />
        </div>
      </Card>
    );
  }
  return (
    <Card className="p-error" role="alert">
      <span className="p-error-mark">
        <PIcon name="alert" />
      </span>
      <h3 id="p-overlay-title">Playback stopped</h3>
      <p>{props.why === "gone" ? "This playback ended on the server. It may have restarted." : "The stream keeps failing."}</p>
      <div className="p-card-actions">
        <button type="button" className="p-action" onClick={props.onAgain}>
          <PIcon name="retry" />
          Play again from {clock(props.at)}
        </button>
        <Back title={props.title} onBack={props.onBack} />
      </div>
    </Card>
  );
}
