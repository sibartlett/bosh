// Home's status strip (specs/web.md#home, DESIGN.md#progress-and-status-bars):
// one slim line above the rows, never two. A move from Plex leads while it
// runs (specs/moving-in.md#progress-and-the-report), with the first scan it
// waits on as its progress, or why it waits and the one thing to do; a
// profile whose Plex history is coming sees one quiet line. With no move,
// the first scan with the most left, how many more run, and Details for
// administrators; once they've finished, that they're ready, until
// dismissed. Screen readers hear it whole: the library, the files ready,
// the time left, and that what's found so far can be played.
import { useEffect, useState, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import type { Me } from "./api";
import { andList, count, scanLeft } from "./format";
import { i18n } from "./i18n";
import { filesReady, useFirstScans, type FirstScan } from "./scanStatus";
import type { components } from "./schema";
import { isAdmin } from "./shell";
import { Button, buttonClass, cx, Icon, type IconName } from "./ui";

type Line = components["schemas"]["HomeLine"];

/** A step of the move, as Home's strip says it: "finding titles here". */
function stepName(step: string): string {
  const key = `home:movingIn.steps.${step}`;
  return /^[a-z_]+$/.test(step) && i18n.exists(key)
    ? i18n.t(key as "home:movingIn.steps.backup")
    : i18n.t("home:movingIn.steps.other");
}

/** The time a scan has left, briefly: "~9 min"; none until it's known. */
function leftShort(seconds: number | null | undefined): string | null {
  if (seconds == null) return null;
  if (seconds < 60) return i18n.t("shell:scan.leftShort.underAMinute");
  const minutes = Math.round(seconds / 60);
  if (minutes < 90) return i18n.t("shell:scan.leftShort.minutes", { n: minutes });
  return i18n.t("shell:scan.leftShort.hours", { n: Math.round(minutes / 60) });
}

/** Ends `text` as a sentence, if it doesn't already. */
const sentence = (text: string) => (/[.…!?]$/.test(text) ? text : `${text}.`);

export function HomeStatus({ me, line }: { me: Me; line: Line | null | undefined }) {
  const { t } = useTranslation(["home", "shell"]);
  const { scans, settled, dismiss } = useFirstScans();
  const running = scans.filter((scan) => scan.running);
  const finished = scans.filter((scan) => !scan.running);
  // The scan that leads keeps the lead while it runs: the strip doesn't
  // swap libraries as their counts pass each other.
  const [leading, setLeading] = useState<string | null>(null);
  const lead = running.find((scan) => scan.library.id === leading) ?? running[0];
  if (settled && lead && lead.library.id !== leading) setLeading(lead.library.id);
  // A scan that finishes while a move from Plex holds the strip isn't said
  // later, out of date: the move's page has it.
  // (A profile whose history is coming has no way there: it hears them.)
  const moving = !!line?.step && !line.history_coming;
  const ended = finished.map((scan) => scan.library.id).join(" ");
  useEffect(() => {
    if (moving && ended) dismiss(ended.split(" "));
  }, [moving, ended, dismiss]);
  const more = running.length - 1;
  const others = lead && more > 0 && <span className="home-strip-more">{t("shell:scan.more", { n: more })}</span>;
  if (line?.history_coming) {
    return (
      <Strip icon="move" kind="quiet" lead={t("movingIn.coming")} label={t("movingIn.fromPlex")}>
        <span>{t("movingIn.comingLine")}</span>
        {lead && <ScanProgress scan={lead} named />}
        {others}
      </Strip>
    );
  }
  if (line?.step) {
    const all = line.steps ?? 1;
    const at = Math.min((line.steps_done ?? 0) + 1, all);
    const waiting = line.waiting === "plex" ? "plex" : line.waiting === "sign_in" ? "signIn" : null;
    return (
      <Strip
        icon={waiting === "plex" ? "offline" : waiting === "signIn" ? "key" : "move"}
        kind="move"
        lead={t("movingIn.title")}
        action={
          <Link
            className={buttonClass(waiting === "signIn" ? "primary" : "secondary", "home-strip-go")}
            to="/settings/moving-in"
          >
            {waiting === "signIn" ? t("movingIn.signIn") : t("movingIn.see")}
          </Link>
        }
      >
        {waiting === "plex" ? (
          <span>{t("movingIn.waitingPlex")}</span>
        ) : waiting === "signIn" ? (
          <span>{t("movingIn.waitingSignIn")}</span>
        ) : (
          <>
            <span>
              <Trans
                t={t}
                i18nKey="movingIn.stripStep"
                values={{ step: stepName(line.step), at, all }}
                components={{
                  name: <span className="home-strip-step-name" />,
                  paren: <span className="home-strip-paren" />,
                }}
              />
            </span>
            {lead && <ScanProgress scan={lead} named />}
            {others}
          </>
        )}
      </Strip>
    );
  }
  if (lead) {
    const admin = isAdmin(me);
    return (
      <Strip
        icon="refresh"
        turning
        lead={t("shell:scan.firstScanOf", { library: lead.library.name })}
        action={
          admin && (
            <Link
              className={buttonClass("secondary", "home-strip-go")}
              to="/settings/libraries"
              aria-label={
                more > 0
                  ? t("shell:scan.detailsMoreOf", { n: more, all: running.length })
                  : t("shell:scan.detailsOf", { library: lead.library.name })
              }
            >
              {more > 0 ? t("shell:scan.detailsMore", { n: more }) : t("shell:scan.details")}
            </Link>
          )
        }
      >
        <ScanProgress scan={lead} />
        {!admin && others}
      </Strip>
    );
  }
  const done = finished[0];
  if (!done) return null;
  return (
    <Strip
      icon="check"
      kind="done"
      // Several may finish: screen readers hear which.
      lead={
        <>
          <span aria-hidden="true">{t("shell:scan.finished")}</span>
          <span className="sr-only">{t("shell:scan.finishedOf", { library: done.library.name })}</span>
        </>
      }
      action={
        <Button
          kind="secondary"
          className="home-strip-go"
          onClick={() => {
            dismiss(finished.map((f) => f.library.id));
            // The button goes with the strip: the page's heading takes the focus.
            const heading = document.querySelector<HTMLElement>(".home h1");
            heading?.setAttribute("tabindex", "-1");
            heading?.addEventListener("blur", () => heading.removeAttribute("tabindex"), { once: true });
            heading?.focus();
          }}
        >
          {t("shell:scan.dismiss")}
        </Button>
      }
    >
      <span>
        {t("shell:scan.ready", {
          count: done.status.files,
          files: count(done.status.files),
          library: done.library.name,
        })}
      </span>
      {finished.length > 1 && (
        <span className="home-strip-more">
          <span aria-hidden="true">{t("shell:scan.more", { n: finished.length - 1 })}</span>
          {/* Dismiss clears them all: screen readers hear each. */}
          <span className="sr-only">
            {t("shell:scan.alsoFinished", { libraries: andList(finished.slice(1).map((f) => f.library.name)) })}
          </span>
        </span>
      )}
    </Strip>
  );
}

function Strip(props: {
  icon: IconName;
  turning?: boolean;
  kind?: "move" | "done" | "quiet";
  lead: ReactNode;
  /** The region's name, when it isn't the lead's. */
  label?: string;
  action?: ReactNode;
  children?: ReactNode;
}) {
  const id = "home-strip";
  return (
    <section
      className={cx("home-strip", props.kind && `is-${props.kind}`)}
      {...(props.label ? { "aria-label": props.label } : { "aria-labelledby": id })}
    >
      <span className="home-strip-icon">
        <Icon name={props.icon} className={cx("size-[18px]", props.turning && "scan-turning")} />
      </span>
      <div className="home-strip-body">
        <h2 id={id} className="home-strip-lead">
          {props.lead}
        </h2>
        {props.children && <span className="home-strip-rest">{props.children}</span>}
      </div>
      {props.action}
    </section>
  );
}

/** A scan's progress in the strip: "TV Shows 595 / 6,638 ▬ ~9 min", said whole. */
function ScanProgress({ scan, named }: { scan: FirstScan; named?: boolean }) {
  const { t } = useTranslation("shell");
  const { library, status } = scan;
  const ready = status.listed && status.found > 0 ? status.grouped / status.found : 0;
  const left = leftShort(status.seconds_left);
  return (
    <span className="home-strip-scan" title={t("scan.playable")}>
      {named && <span className="home-strip-lib">{library.name}</span>}
      <span className="home-strip-count" aria-hidden="true">
        {status.listed
          ? t("scan.countOf", { ready: count(status.grouped), total: count(status.found) })
          : t("scan.countSoFar", { ready: count(status.grouped) })}
      </span>
      <progress
        className="scan-bar home-strip-bar"
        max={1}
        value={ready}
        aria-label={t("scan.progress", { library: library.name })}
      />
      {left && (
        <span className="home-strip-left" aria-hidden="true">
          {left}
        </span>
      )}
      <span className="sr-only">
        {[filesReady(status), scanLeft(status.seconds_left), t("scan.playable")].map(sentence).join(" ")}
      </span>
    </span>
  );
}
