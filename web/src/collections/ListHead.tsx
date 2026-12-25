// The top of a collection's, a playlist's and a box set's page
// (DESIGN.md#the-top-of-a-lists-page): the way back, on the backdrop where
// there is one, then the cover beside the name, a facts line, the summary,
// a quiet box, the actions and what they just did. Each page gives what is
// its own. A TV, a controller and the arrow keys start on Play.
import { useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { Picture, PlayMark } from "../browse";
import { wideWidths } from "../pictures";
import { SearchBack } from "../SearchBack";
import { Button, Icon, NamesIn, Skeleton, Stale, UndoNote, type IconName, type Note } from "../ui";
import type { ruleWords } from "./rules";
import "./collections.css";
import "./list-head.css";

export function ListHead(props: {
  /** The page above it: none until its library is known. */
  back?: { to: string; label: string } | null;
  backdrop?: { address: string; width?: number | null; height?: number | null } | null;
  stale: { error: Error | null; retry: () => void };
  cover: ReactNode;
  name: string;
  facts: string;
  summary?: string | null;
  /** Under the summary: a quiet box, or what a watcher reads. */
  about?: ReactNode;
  play: {
    /** Play, unless it names what it plays. */
    label?: string;
    /** Whether there's anything to play: with nothing, a press still starts it, to say so. */
    ready: boolean;
    /** While what the list holds isn't known yet. */
    loading?: boolean;
    /** None until it's known what the list holds: a press does nothing. */
    start?: () => void;
  };
  shuffle?: { ready: boolean; start: () => void };
  /** After Play and Shuffle: More, or Edit. */
  actions?: ReactNode;
  note: Note | null;
  /** After the note: another way on. */
  noteLink?: ReactNode;
}) {
  const { t } = useTranslation("collections");
  // A backdrop that didn't load: the plain head instead.
  const [failed, setFailed] = useState<string>();
  const { play, shuffle, stale } = props;
  const backdrop = props.backdrop && props.backdrop.address !== failed ? props.backdrop : null;
  const back = (
    <SearchBack art={!!backdrop} plainClass="cl-back">
      {props.back && (
        <Link className={backdrop ? "back on-art" : "cl-back"} to={props.back.to}>
          <Icon name="left" />
          {props.back.label}
        </Link>
      )}
    </SearchBack>
  );
  return (
    <>
      <Stale className="cl-stale" error={stale.error} retry={stale.retry} />
      {/* One element either way, so the way back keeps focus when the backdrop fails. */}
      <div className={backdrop ? "film-banner cl-banner" : undefined}>
        {backdrop && (
          <Picture
            key={backdrop.address}
            src={backdrop.address}
            width={backdrop.width}
            height={backdrop.height}
            widths={wideWidths}
            sizes="100vw"
            eager
            onError={() => setFailed(backdrop.address)}
          />
        )}
        {back}
      </div>
      <div className="cl-head">
        <div className="cl-head-art">{props.cover}</div>
        <div className="cl-head-text">
          <h1>
            <bdi>{props.name}</bdi>
          </h1>
          <p className="cl-facts">{props.facts}</p>
          {props.summary && (
            <p className="cl-summary" dir="auto">
              {props.summary}
            </p>
          )}
          {props.about}
          <div className="cl-actions">
            {/* Play is where the page starts, once it's known whether it plays. */}
            {play.loading && <span hidden data-start-wait />}
            <button
              data-page-start=""
              type="button"
              className="cl-play"
              aria-disabled={!play.ready || undefined}
              onClick={play.start}
            >
              <PlayMark />
              {play.label ?? t("page.play")}
            </button>
            {shuffle && (
              <Button kind="quiet" icon="shuffle" disabled={!shuffle.ready} onClick={shuffle.start}>
                {t("page.shuffle")}
              </Button>
            )}
            {props.actions}
          </div>
          <UndoNote className="cl-note" note={props.note}>
            {props.noteLink}
          </UndoNote>
        </div>
      </div>
    </>
  );
}

/** Its shape while it loads: the way back, the cover and the title's lines. */
export function ListHeadSkeleton({ square }: { square?: boolean }) {
  return (
    <>
      <Skeleton className="cl-back-bone" />
      <div className="cl-head">
        <Skeleton className={square ? "cl-head-art pl-cover" : "cl-head-art cover"} />
        <div>
          <Skeleton className="title-bone" />
          <Skeleton className="line-bone" />
          <Skeleton className="line-bone" />
        </div>
      </div>
    </>
  );
}

/** A quiet box under the summary: what keeps the list, or who sees it, its first words bold. */
export function QuietBox({ icon, name, children }: { icon: IconName; name: ReactNode; children: ReactNode }) {
  return (
    <div className="cl-source">
      <Icon name={icon} />
      <div className="cl-source-body">
        <span className="cl-source-name">{name}</span>
        {children}
      </div>
    </div>
  );
}

/** What a smart list's rule says, in words; `forEach` where any part of it is the viewer's own. */
export function RuleBox({ words, forEach }: { words: ReturnType<typeof ruleWords>; forEach?: boolean }) {
  const { t } = useTranslation("collections");
  return (
    <QuietBox
      icon="rule"
      name={
        <>
          {t("source.updatesItself")}
          {forEach && (
            <span className="cl-viewer">
              <Icon name="person" />
              {t("source.forEach")}
            </span>
          )}
        </>
      }
    >
      <span className="cl-rule-lead">{words.lead}</span>
      {words.lines.length > 0 && (
        <ul className="cl-rule-list">
          {words.lines.map((line, i) => (
            <li key={i}>
              <NamesIn text={line} names={words.named} />
            </li>
          ))}
        </ul>
      )}
    </QuietBox>
  );
}
