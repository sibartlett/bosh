// Home shows the move from Plex or the first scans, never both.
// See DESIGN.md#progress-and-status-bars.
import { useEffect, useRef, useState, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { isAdmin, type Me } from "./api";
import { count, percent, scanLeft } from "./format";
import { i18n } from "./i18n";
import { filesReady, useFirstScans, type FirstScan } from "./scanStatus";
import type { components } from "./schema";
import { Button, buttonClass, cx, Icon, type IconName } from "./ui";

type Line = components["schemas"]["HomeLine"];

/** Focus for what leaves Home with nothing in its place: its heading. */
export function focusHomeHeading() {
  const heading = document.querySelector<HTMLElement>(".home h1");
  heading?.setAttribute("tabindex", "-1");
  heading?.addEventListener("blur", () => heading.removeAttribute("tabindex"), { once: true });
  heading?.focus({ preventScroll: true });
}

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

export function HomeStatus({
  me,
  line,
  emptyState,
  adding = false,
}: {
  /** What an empty Home says when nothing is on its way. */
  emptyState?: ReactNode;
  /** Whether a library is being added in `emptyState`, which then stays while a scan leads. */
  adding?: boolean;
  me: Me;
  line: Line | null | undefined;
}) {
  const { t } = useTranslation(["home", "shell"]);
  // A scan that finishes while a move from Plex holds the strip isn't said
  // later, out of date: the move's page has it.
  // (A profile whose history is coming has no way there: it hears them.)
  const moving = !!line?.step && !line.history_coming;
  const { scans, settled, pending, dismiss } = useFirstScans(me.profile.id, moving);
  const running = scans.filter((scan) => scan.running);
  const finished = scans.filter((scan) => !scan.running);
  // The scan that leads keeps the lead while it runs: the strip doesn't
  // swap libraries as their counts pass each other.
  const [leading, setLeading] = useState<string | null>(null);
  const lead = running.find((scan) => scan.library.id === leading) ?? running[0];
  if (settled && lead && lead.library.id !== leading) setLeading(lead.library.id);
  const drawn = useRef(false);
  // How far the scan leading was last said to be, in quarters: it's said
  // once its files are listed, and never goes back as it yields to other work.
  const [said, setSaid] = useState<{ library: string; quarter: number } | null>(null);
  if (lead?.status.listed) {
    const quarter = lead.status.found ? Math.floor((4 * lead.status.grouped) / lead.status.found) : 0;
    if (said?.library !== lead.library.id || quarter > said.quarter) setSaid({ library: lead.library.id, quarter });
  }
  // The last scan ending takes See the scan away. Focus on it goes to Dismiss, in its place.
  const onDetails = useRef(false);
  const dismissButton = useRef<HTMLButtonElement>(null);
  const leads = !!lead;
  useEffect(() => {
    if (leads || !onDetails.current) return;
    onDetails.current = false;
    dismissButton.current?.focus({ preventScroll: true });
  }, [leads]);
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
          <span>{t(line.wrong_account ? "movingIn.waitingOwner" : "movingIn.waitingSignIn")}</span>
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
  const main = lead ?? finished[0];
  // Opened, and not known yet whether a first scan runs: nothing, rather than
  // an empty state the strip then replaces. A remote waits too (shell/tv.ts),
  // as the strip changes where it starts.
  if (!lead && pending && !drawn.current) return <span hidden data-start-wait />;
  drawn.current = true;
  const strip = main && (lead || settled);
  const waiting = !!emptyState;
  const other = running.find((scan) => scan !== lead);
  const ready = ({ library, status }: FirstScan) =>
    t("shell:scan.ready", { library: library.name, count: status.files, files: count(status.files) });
  return (
    <>
      {strip && (
        <section
          className="home-strip getting-ready"
          data-start-at="arrivals"
          data-nav-vertical=""
          aria-labelledby="home-strip"
        >
          <h2 id="home-strip">
            {!lead ? (
              t("shell:scan.finished")
            ) : waiting ? (
              t("shell:scan.gettingReady")
            ) : (
              <>
                <span className="max-[851px]:sr-only">{t("shell:scan.heading", { library: lead.library.name })}</span>
                <span className="min-[851px]:hidden" aria-hidden="true">
                  {lead.library.name}
                </span>
              </>
            )}
          </h2>
          {lead ? (
            isAdmin(me) && (
              <Link
                className={buttonClass("secondary", "home-strip-go")}
                to="/settings/libraries"
                onFocus={() => (onDetails.current = true)}
                onBlur={() => (onDetails.current = false)}
              >
                {t("shell:scan.details")}
              </Link>
            )
          ) : (
            <Button
              ref={dismissButton}
              kind="secondary"
              className="home-strip-go"
              onClick={() => {
                dismiss(finished.map((f) => f.library.id));
                focusHomeHeading();
              }}
            >
              {t("shell:scan.dismiss")}
            </Button>
          )}
          <div className="ready-progress">
            {lead ? (
              <>
                {waiting && <strong>{lead.library.name}</strong>}
                <ScanProgress scan={lead} />
              </>
            ) : (
              ready(main)
            )}
          </div>
          <div className="ready-other" aria-live="polite">
            {other && (
              <div>
                {more === 1
                  ? t("shell:scan.alsoScanning", { library: other.library.name })
                  : t("shell:scan.more", { n: more })}
              </div>
            )}
            {finished
              .filter((scan) => scan !== main)
              .map((scan) => (
                <div key={scan.library.id}>{ready(scan)}</div>
              ))}
            {lead
              ? said?.library === lead.library.id && (
                  <span className="sr-only">
                    {t("shell:scan.milestone", { library: lead.library.name, percent: percent(said.quarter * 25) })}
                  </span>
                )
              : finished.map((scan) => (
                  <span key={scan.library.id} className="sr-only">
                    {t("shell:scan.finishedOf", { library: scan.library.name })}
                  </span>
                ))}
          </div>
        </section>
      )}
      {lead && waiting && !adding ? <p className="text-ink-soft">{t("shell:scan.waiting")}</p> : emptyState}
    </>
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
