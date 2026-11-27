// A program's detail (DESIGN.md#live-tv, "A program's detail"): the
// channel's plate, the title, the day, time and length (with how far it is
// while on), the guide's line and summary, and Watch while it's on.
// Recording comes with recordings (phase 3's wave 4); a program isn't
// matched to a work yet, so there's no picture or link to one.
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { duration } from "../../format";
import { locale } from "../../i18n";
import { Icon } from "../../ui";
import { ChannelLogo } from "../logo";
import { programLine, timeSpan } from "../player/data";
import { channelLabel, type ChannelView, type ProgramView } from "../watch";

export function ProgramDialog(props: { channel: ChannelView; program: ProgramView; onWatch: () => void; onClose: () => void }) {
  const { t } = useTranslation("live");
  const dialog = useRef<HTMLDialogElement>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  useEffect(() => {
    const element = dialog.current;
    if (!element) return;
    if (typeof element.showModal === "function") element.showModal();
    else element.setAttribute("open", "");
    heading.current?.focus({ preventScroll: true });
    return () => {
      if (typeof element.close === "function" && element.open) element.close();
    };
  }, []);
  const { channel, program: p } = props;
  const now = Date.now();
  const on = p.start <= now && now < p.stop;
  const past = p.stop <= now;
  const start = new Date(p.start);
  const today = new Date(now);
  const sameDay = start.toDateString() === today.toDateString();
  const dayWords = on ? t("program.onNow") : sameDay ? (past ? t("program.earlierToday") : t("program.today")) : start.toLocaleDateString(locale(), { weekday: "long", month: "long", day: "numeric" });
  const line = programLine(p);
  const left = Math.max(1, Math.round((p.stop - now) / 60_000));
  const share = on ? (now - p.start) / (p.stop - p.start) : 0;
  const facts = [line, `${dayWords}, ${timeSpan(p.start, p.stop)}`, duration(p.stop - p.start), p.year ? String(p.year) : null, p.rating].filter(Boolean);
  return (
    <dialog
      ref={dialog}
      className="lv-dialog"
      aria-labelledby="lv-dlg-title"
      onCancel={(event) => {
        event.preventDefault();
        props.onClose();
      }}
      onClick={(event) => {
        if (event.target === dialog.current) props.onClose();
      }}
    >
      <div className="lv-dlg-hero">
        <span className="lv-dlg-plate">
          <ChannelLogo id={channel.id} name={channel.name} logo={channel.logo} offline={channel.offline} className="lv-dlg-logo" />
        </span>
        <button type="button" className="lv-dlg-x" aria-label={t("program.close")} onClick={props.onClose}>
          <Icon name="close" className="lv-icon" />
        </button>
        <div className="lv-dlg-over">
          <p className="lv-dlg-ch">
            <span>{channelLabel(channel)}</span>
          </p>
        </div>
      </div>
      <div className="lv-dlg-body">
        <h2 id="lv-dlg-title" ref={heading} tabIndex={-1}>
          {p.title}
        </h2>
        <p className="lv-dlg-line">
          {facts.join(" · ")}
          {p.new && <span className="lv-tag">{t("guide.newTag")}</span>}
          {p.live && <span className="lv-tag">{t("guide.liveTag")}</span>}
        </p>
        {on && (
          <div className="lv-dlg-progress">
            <progress max={1} value={share} aria-label={t("program.howFar")} />
            <span>{t("guide.left", { count: left })}</span>
          </div>
        )}
        {p.description ? <p className="lv-dlg-summary">{p.description}</p> : <p className="lv-dlg-summary muted">{past ? t("program.aired") : t("program.noSummary")}</p>}
        {p.categories.length > 0 && <p className="lv-dlg-cats">{p.categories.join(" · ")}</p>}
        {channel.offline && (
          <div className="lv-notice trouble">
            <Icon name="offline" className="lv-icon" />
            <p>
              <strong>{t("program.offline", { name: channel.name })}</strong> {t("program.offlineLine")}
            </p>
          </div>
        )}
        <div className="lv-dlg-actions">
          {on && (
            <button type="button" className="lv-btn primary" onClick={props.onWatch}>
              <Icon name="play" className="lv-icon" />
              {t("program.watch")}
            </button>
          )}
          {!on && !past && (
            <button type="button" className="lv-btn secondary" onClick={props.onWatch}>
              <Icon name="play" className="lv-icon" />
              {t("program.watchChannel", { name: channel.name })}
            </button>
          )}
        </div>
      </div>
    </dialog>
  );
}
