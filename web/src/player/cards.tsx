// The player's cards over the picture (mockups/web/player.js, the overlay):
// the resume question, starting, why it can't play, and the end. Each
// takes the focus to its first action as it shows.
import { useEffect, useRef, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { clock, duration } from "../format";
import { t } from "../i18n";
import { PIcon } from "./icons";
import { closePlayer } from "./store";
import { reasonWords, type Problem } from "./problems";

function Card(props: { className?: string; role?: "status" | "alert"; focus?: boolean; children: ReactNode }) {
  const ref = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (props.focus === false) return;
    ref.current
      ?.querySelector<HTMLElement>(".p-card-actions button, .p-card-actions a")
      ?.focus({ preventScroll: true });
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
  const { t } = useTranslation("player");
  const title = <bdi>{props.title}</bdi>;
  return (
    <button type="button" className="p-quiet" onClick={props.onBack}>
      <span>
        {props.title ? (
          <Trans t={t} i18nKey={props.cancel ? "cards.cancelBackTo" : "cards.backTo"} components={{ title }} />
        ) : props.cancel ? (
          t("cards.cancelBack")
        ) : (
          t("cards.back")
        )}
      </span>
    </button>
  );
}

/** Asked when the player opens without being told where to start: a bookmark, a reload. */
export function ResumeCard(props: {
  title: string | null;
  at: number;
  length: number | null;
  onResume: () => void;
  onStartOver: () => void;
}) {
  const { t } = useTranslation("player");
  return (
    <Card>
      <h2 id="p-overlay-title">
        {props.title ? (
          <Trans t={t} i18nKey="cards.resumeTitle" components={{ title: <bdi>{props.title}</bdi> }} />
        ) : (
          t("cards.resume")
        )}
      </h2>
      <p>
        {props.length
          ? t("cards.stoppedAtLeft", { at: clock(props.at), left: duration(props.length - props.at) })
          : t("cards.stoppedAt", { at: clock(props.at) })}
      </p>
      <div className="p-card-actions">
        <button type="button" className="p-action" onClick={props.onResume}>
          <PIcon name="play" />
          {t("cards.resumeFrom", { at: clock(props.at) })}
        </button>
        <button type="button" className="p-quiet" onClick={props.onStartOver}>
          <PIcon name="restart" />
          {t("cards.startOver")}
        </button>
      </div>
    </Card>
  );
}

/** A card that says what starts, over a spinner. */
function Starting(props: { heading: ReactNode; line: string; focus?: boolean; children: ReactNode }) {
  return (
    <Card className="p-starting" role="status" focus={props.focus}>
      <svg className="p-card-spinner" viewBox="0 0 48 48" aria-hidden="true">
        <circle cx="24" cy="24" r="20" />
      </svg>
      <h2 id="p-overlay-title">{props.heading}</h2>
      <p>{props.line}</p>
      <div className="p-card-actions">{props.children}</div>
    </Card>
  );
}

/** A title starting on a device, paused here meanwhile. */
export function MovingCard(props: { title: string | null; device: string; at: number; onKeep: () => void }) {
  const { t } = useTranslation("player");
  const { title, device: name } = props;
  return (
    <Starting
      heading={
        title ? (
          <Trans t={t} i18nKey="cast.startingTitle" components={{ title: <bdi>{title}</bdi> }} values={{ name }} />
        ) : (
          t("cast.startingTitleUnnamed", { name })
        )
      }
      line={t("cast.startingBody", { at: clock(props.at) })}
    >
      <button type="button" className="p-action" onClick={props.onKeep}>
        <PIcon name="play" />
        {t("cast.keepHere")}
      </button>
    </Starting>
  );
}

export function StartingCard(props: {
  notice?: string;
  title: string | null;
  /** What it waits for: the server's answer, a conversion's first picture, or a stream's. */
  waiting: "answer" | "conversion" | "stream";
  /** Pauses it before it starts, once there's something to pause: the card covers the player's own Pause. */
  onPause?: () => void;
  onBack: () => void;
}) {
  const { t } = useTranslation("player");
  const pause = useRef<HTMLButtonElement>(null);
  const pausable = !!props.onPause;
  // Space and Enter pause, rather than go back: Pause takes the focus where
  // the card's Cancel has it, a control the card covers, or nothing. Not from
  // a panel, or anything else in use.
  useEffect(() => {
    const at = document.activeElement;
    if (!at || at.matches("body, .p-overlay *, .p-bottom *, .p-center *, .p-cornered *"))
      pause.current?.focus({ preventScroll: true });
  }, [pausable]);
  return (
    <Starting
      focus={!pausable}
      heading={
        props.title ? (
          <Trans t={t} i18nKey="cards.startingTitle" components={{ title: <bdi>{props.title}</bdi> }} />
        ) : (
          t("cards.starting")
        )
      }
      line={
        props.notice ??
        (props.waiting === "conversion"
          ? t("cards.converting")
          : props.waiting === "stream"
            ? t("cards.loading")
            : t("cards.asking"))
      }
    >
      {props.onPause && (
        <button ref={pause} type="button" className="p-action" onClick={props.onPause}>
          <PIcon name="pause" />
          {t("ui.pause")}
        </button>
      )}
      <Back title={props.title} onBack={props.onBack} cancel />
    </Starting>
  );
}

/** What the card says for each problem: its title, its words, who can change it, and its main action. */
function words(
  problem: Problem,
  name: string,
  admin: boolean,
  owner?: string | null,
): { title: string; message: ReactNode; who?: ReactNode; retry?: string; home?: boolean } {
  switch (problem.kind) {
    case "not-playable":
      return {
        title: t("player:cards.notHere"),
        message: <Trans ns="player" i18nKey="cards.noCopy" components={{ name: <bdi>{name}</bdi> }} />,
      };
    case "no-streams":
      return { title: t("player:cards.notHere"), message: t(`player:noStreams.${problem.why}`) };
    case "no-conversion":
      return {
        title: t("player:cards.notHere"),
        message: <Trans ns="player" i18nKey="cards.noConversion" components={{ name: <bdi>{name}</bdi> }} />,
        who: admin ? (
          <Link className="p-link" to="/settings/playback">
            {t("player:cards.turnOnConversion")}
          </Link>
        ) : owner ? (
          t("player:cards.askOwnerNamed", { owner })
        ) : (
          t("player:cards.askOwner")
        ),
      };
    case "unavailable":
      return {
        title: t("player:cards.unavailable", { name }),
        // Who can bring it back, to someone who can't.
        message: admin
          ? t("player:cards.unavailableBody")
          : owner
            ? t("player:cards.unavailableWatcherNamed", { owner })
            : t("player:cards.unavailableWatcher"),
        retry: t("player:cards.tryAgain"),
      };
    case "nothing-here":
      return { title: t("player:cards.nothingHere"), message: t("player:cards.nothingHereBody"), home: true };
    case "no-transcoder":
      return {
        title: t("player:cards.cantStart", { name }),
        message: t("player:cards.noTranscoder"),
        retry: t("player:cards.tryAgain"),
      };
    case "limit":
      return { title: t("player:cards.tooMany"), message: problem.message, retry: t("player:cards.tryAgain") };
    case "other":
      return { title: t("player:cards.cantPlayNow"), message: problem.message, retry: t("player:cards.tryAgain") };
  }
}

export function ErrorCard(props: {
  problem: Problem;
  title: string | null;
  admin: boolean;
  /** Who runs the server, by name, for the words that say who can change a rule. */
  owner?: string | null;
  onRetry: () => void;
  onBack: () => void;
}) {
  const { t } = useTranslation(["common", "player"]);
  const said = words(props.problem, props.title ?? t("player:cards.this"), props.admin, props.owner);
  const reasons = "reasons" in props.problem ? props.problem.reasons : [];
  // Unavailable and Nothing here aren't failures: neutral, the offline icon for the one.
  const trouble = props.problem.kind === "unavailable" || props.problem.kind === "nothing-here";
  return (
    <Card className="p-error" role="alert">
      <span className={trouble ? "p-error-mark is-trouble" : "p-error-mark"}>
        <PIcon
          name={
            props.problem.kind === "unavailable"
              ? "offline"
              : props.problem.kind === "nothing-here"
                ? "search"
                : "alert"
          }
        />
      </span>
      <h2 id="p-overlay-title">{said.title}</h2>
      <p>{said.message}</p>
      {reasons.length > 0 && (
        <ul>
          {reasonWords(reasons).map((said) => (
            <li key={said}>{said}</li>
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
        {said.home ? (
          // A title it can't see isn't named, even one the address came with.
          <Link className="p-action" to="/" onClick={() => closePlayer()}>
            {t("player:cards.home")}
          </Link>
        ) : (
          <Back title={props.title} onBack={props.onBack} />
        )}
      </div>
    </Card>
  );
}

/** Playing ended: played to the end, or the server ended it, or the stream kept failing. */
export function EndedCard(props: {
  why: "end" | "gone" | "failing";
  /** Stopped by an administrator in Activity: who, and their message. */
  stop?: { by: string; message: string | null };
  title: string | null;
  at: number;
  /** What's next in the queue, played to its end with autoplay off: offered first. */
  next?: { label: string; onPlay: () => void };
  onAgain: () => void;
  onBack: () => void;
}) {
  const { t } = useTranslation(["player", "queue"]);
  if (props.why === "end") {
    return (
      <Card>
        <h2 id="p-overlay-title">
          {props.title ? (
            <Trans t={t} i18nKey="cards.finishedTitle" components={{ title: <bdi>{props.title}</bdi> }} />
          ) : (
            t("cards.finished")
          )}
        </h2>
        <div className="p-card-actions">
          {props.next && (
            <button type="button" className="p-action" onClick={props.next.onPlay}>
              <PIcon name="play" />
              {t("queue:upNextCard.playTitle", { title: props.next.label })}
            </button>
          )}
          <button type="button" className={props.next ? "p-quiet" : "p-action"} onClick={props.onAgain}>
            <PIcon name="restart" />
            {t("cards.playAgain")}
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
      <h2 id="p-overlay-title">
        {props.stop ? (
          <Trans t={t} i18nKey="cards.stoppedBy" components={{ name: <bdi /> }} values={{ name: props.stop.by }} />
        ) : (
          t("cards.stopped")
        )}
      </h2>
      {props.stop ? (
        // Their words, as text: never read as markup.
        props.stop.message ? (
          <p className="p-card-message">
            <Trans
              t={t}
              i18nKey="cards.stopMessage"
              components={{ message: <bdi /> }}
              values={{ message: props.stop.message }}
            />
          </p>
        ) : (
          <p>{t("cards.stoppedNoMessage")}</p>
        )
      ) : (
        <p>{props.why === "gone" ? t("cards.endedOnServer") : t("cards.keepsFailing")}</p>
      )}
      <div className="p-card-actions">
        <button type="button" className="p-action" onClick={props.onAgain}>
          <PIcon name="retry" />
          {t("cards.playAgainFrom", { at: clock(props.at) })}
        </button>
        <Back title={props.title} onBack={props.onBack} />
      </div>
    </Card>
  );
}
