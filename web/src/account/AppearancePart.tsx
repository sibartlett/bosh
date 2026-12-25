// Account → Profile → Appearance (DESIGN.md#appearance; mockups/web/account.js):
// the profile's theme, text size and font set, each drawn in itself, and
// this browser's light or dark, beside a film page in small. Choosing saves
// at once and redraws Bosh in it: the page itself is the preview. Only the
// profile itself sees this, on its own page (accounts.md#appearance).
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type KeyboardEvent } from "react";
import { useTranslation } from "react-i18next";
import { useLocation } from "react-router";
import { api, workQuery, type Me, type WorkInfo } from "../api";
import { isDropped, noteIfMovedOn } from "../askedAs";
import { duration } from "../format";
import { newUuid } from "../profile";
import { homeQuery } from "../home";
import { asError, Section, useSay } from "../settings/common";
import {
  boshLook,
  fontSets,
  holdLook,
  known,
  palettes,
  savingFor,
  showProfileLook,
  textSizes,
  type Appearance,
  type TextSize,
} from "../shell/look";
import { applyTheme, useTheme, type Theme } from "../shell/theme";
import { Icon, Problem, Segmented } from "../ui";
import { profileQuery, type Profile } from "./data";
import { useProfileChange } from "./ProfileArea";
import { meQuery } from "../signin/session";
import "./look.css";

/** Its address: the user menu's Theme and fonts row opens it. */
export const appearanceId = "appearance";

/** How long an arrowed-to choice stands before it's sent. */
export const SETTLE_MS = 600;

/**
 * This page's choices, in order: its own id, new each time it loads, and
 * how many it has made. Each change sends its place, so the server keeps
 * the last chosen however the requests arrive (accounts.md#appearance).
 */
const page = newUuid();
let choices = 0;

export function AppearancePart({ profile }: { profile: Profile }) {
  const { t } = useTranslation(["account", "common"]);
  const say = useSay();
  const client = useQueryClient();
  const change = useProfileChange(profile.id);
  const [saved, setSaved] = useState(false);
  const theme = useTheme();
  const section = useArrivedAt();
  // This tab's own choices while they're saved: each shows at once, the
  // latest over the earlier, and the last answer replaces them.
  const [chosen, setChosen] = useState<Appearance | null>(null);
  const look = chosen ?? known(profile.appearance ?? boshLook);
  const film = useFilm();
  // Drawn as who's signed in, so the shell, the logo and this page redraw in it at once.
  // Not once another profile is signed in, or no one is: an answer that comes late leaves their look alone.
  const draw = (drawn: Appearance) => {
    const me = client.getQueryState<Me>(meQuery.queryKey);
    if (me?.error || me?.data?.profile.id !== profile.id) return;
    showProfileLook(profile.id, drawn);
    client.setQueryData<Me>(meQuery.queryKey, (me) =>
      me && me.profile.id === profile.id ? { ...me, profile: { ...me.profile, appearance: drawn } } : me,
    );
  };
  // Every part chosen since the last save ended, and when the latest was
  // chosen: what a tab going away sends at once, in case the requests
  // queued behind one on its way never go.
  const unsaved = useRef<{ what: Partial<Appearance>; n: number } | null>(null);
  // Sends a choice: each in turn (the profile's scope); only the last one's end redraws and says so.
  // Its place among the page's choices goes with it, so the server keeps the last however the requests arrive.
  const send = (what: Partial<Appearance>, n: number, said: string, release: () => void) => {
    change
      .mutateAsync({ change: { appearance: { ...what, order: { page, n } } }, said })
      .then((answer) => {
        if (savingFor(profile.id) > 1) return;
        draw(known(answer.appearance));
        setSaved(true);
        say(said);
      })
      .catch(() => {
        if (savingFor(profile.id) > 1) return;
        // Refused or not sent: drawn as the server last said.
        const kept = client.getQueryData<Profile>(profileQuery(profile.id).queryKey) ?? profile;
        draw(known(kept.appearance));
      })
      .finally(() => {
        release();
        if (savingFor(profile.id) === 0) {
          setChosen(null);
          unsaved.current = null;
        }
      });
  };
  // A choice arrowed to, drawn but not yet sent: arrowing through the
  // choices sends only the one it settles on (#243). What each part says,
  // by part, so a part chosen again says only its latest.
  type Saying = Partial<Record<keyof Appearance, string>>;
  const settling = useRef<{
    what: Partial<Appearance>;
    n: number;
    said: Saying;
    release: () => void;
    timer: ReturnType<typeof setTimeout>;
  } | null>(null);
  const arrowed = useRef(false);
  const words = (said: Saying) => Object.values(said).join(" ");
  const settle = () => {
    const waiting = settling.current;
    if (!waiting) return;
    settling.current = null;
    clearTimeout(waiting.timer);
    send(waiting.what, waiting.n, words(waiting.said), waiting.release);
  };
  const stillMine = () => client.getQueryData<Me>(meQuery.queryKey)?.profile.id === profile.id;
  // Leaving the page sends what was settling, rather than lose it; but
  // only while this profile is still the one signed in (a switch or
  // signing out drops it: the server would refuse it from anyone else).
  const leave = () => {
    const waiting = settling.current;
    if (!waiting) return;
    if (stillMine()) return settle();
    noteIfMovedOn(profile.id);
    settling.current = null;
    clearTimeout(waiting.timer);
    waiting.release();
  };
  const leaveRef = useRef(leave);
  const settleRef = useRef(settle);
  useEffect(() => {
    leaveRef.current = leave;
    settleRef.current = settle;
  });
  useEffect(() => () => leaveRef.current(), []);
  // The tab closed or reloaded (`gone`), or hidden (a phone's browser may
  // discard a hidden tab without a word): what's unsent goes at once, kept
  // alive past the page. Hidden, a choice still settling goes as it would
  // have; gone, straight away. And while one is on its way, every part
  // chosen since goes as the latest choice, since those queued behind it
  // may never go. The server keeps the last chosen, so the one on its way
  // can't land over it.
  useEffect(() => {
    const going = (gone: boolean) => {
      const waiting = settling.current;
      if (!waiting && savingFor(profile.id) < 2) return;
      if (!stillMine()) return leaveRef.current();
      if (waiting && !gone) settleRef.current();
      else if (waiting) {
        settling.current = null;
        clearTimeout(waiting.timer);
      }
      const latest = unsaved.current;
      if (latest && (gone || savingFor(profile.id) > 1))
        void api.PATCH("/api/v1/profiles/{id}", {
          params: { path: { id: profile.id } },
          body: { appearance: { ...latest.what, order: { page, n: latest.n } } },
          keepalive: true,
        });
      if (waiting && gone) waiting.release();
    };
    const closed = () => going(true);
    const hidden = () => {
      if (document.visibilityState === "hidden") going(false);
    };
    // Back from the back/forward cache: the server's look, asked again.
    const back = (event: PageTransitionEvent) => {
      if (!event.persisted) return;
      if (savingFor(profile.id) === 0) setChosen(null);
      void client.invalidateQueries({ queryKey: profileQuery(profile.id).queryKey });
    };
    globalThis.addEventListener("pagehide", closed);
    globalThis.addEventListener("pageshow", back);
    document.addEventListener("visibilitychange", hidden);
    return () => {
      globalThis.removeEventListener("pagehide", closed);
      globalThis.removeEventListener("pageshow", back);
      document.removeEventListener("visibilitychange", hidden);
    };
  }, [profile.id]);
  const save = (what: Partial<Appearance>, said: string) => {
    const byArrow = arrowed.current;
    arrowed.current = false;
    const next = { ...look, ...what };
    if (next.theme === look.theme && next.fonts === look.fonts && next.size === look.size) return;
    setSaved(false);
    // Held first, so nothing draws the profile's older look over this one.
    const release = holdLook(profile.id);
    setChosen(next);
    draw(next);
    // One still settling goes with this one, as a single change, and each part is said.
    const waiting = settling.current;
    if (waiting) {
      settling.current = null;
      clearTimeout(waiting.timer);
      waiting.release();
    }
    const all = { ...waiting?.what, ...what };
    const saying: Saying = { ...waiting?.said };
    for (const key of Object.keys(what) as (keyof Appearance)[]) {
      delete saying[key];
      saying[key] = said;
    }
    choices += 1;
    const n = choices;
    unsaved.current = { what: { ...unsaved.current?.what, ...all }, n };
    if (!byArrow) return send(all, n, words(saying), release);
    settling.current = { what: all, n, said: saying, release, timer: setTimeout(settle, SETTLE_MS) };
  };
  // Arrow keys move a radio group's choice as they go: those changes settle
  // first. The change comes in the same task as its key, so the mark goes after.
  const arrowing = (event: KeyboardEvent) => {
    if (!event.key.startsWith("Arrow")) return;
    arrowed.current = true;
    setTimeout(() => {
      arrowed.current = false;
    });
  };
  return (
    <Section id="account-look" title={t("look.title")} saved={saved && !change.isPending}>
      <div ref={section} id={appearanceId} className="look flex flex-col gap-4">
        <p className="text-base text-ink-soft">{t("look.line")}</p>
        <div className="look-layout">
          <div className="look-choices">
            <fieldset className="look-set">
              <legend>{t("look.theme")}</legend>
              <div className="look-themes" onKeyDown={arrowing}>
                {palettes.map((palette) => (
                  <label key={palette} className="look-theme">
                    <input
                      type="radio"
                      name="look-palette"
                      value={palette}
                      aria-label={`${t(`common:palettes.${palette}`)}: ${t(`look.palettes.${palette}` as "look.palettes.bosh")}`}
                      checked={look.theme === palette}
                      onChange={() =>
                        save(
                          { theme: palette },
                          t("look.themeSaid", { name: t(`common:palettes.${palette}`), profile: profile.name }),
                        )
                      }
                    />
                    {/* The palette on each half too: the built CSS stands in for light-dark()
                        (older TVs lack it) by resolving each colour where its palette is set,
                        so it's set again under each half's own light or dark. */}
                    <span className="look-swatch" data-palette={palette} aria-hidden="true">
                      <span className="look-half is-light" data-palette={palette}>
                        <SwatchPage />
                      </span>
                      <span className="look-half is-dark" data-palette={palette}>
                        <SwatchPage />
                      </span>
                    </span>
                    <span className="look-check">
                      <Icon name="check" />
                    </span>
                    <span className="look-name">{t(`common:palettes.${palette}`)}</span>
                    <span className="look-line">{t(`look.palettes.${palette}` as "look.palettes.bosh")}</span>
                  </label>
                ))}
              </div>
            </fieldset>
            <div className="flex flex-col gap-1.5">
              <Segmented<TextSize>
                legend={t("look.size")}
                value={look.size}
                choices={textSizes.map((size) => ({
                  value: size,
                  label: t(`look.sizes.${size}` as "look.sizes.standard"),
                }))}
                onChange={(size) =>
                  save(
                    { size },
                    t("look.sizeSaid", {
                      size: t(`look.sizes.${size}` as "look.sizes.standard"),
                      profile: profile.name,
                    }),
                  )
                }
              />
              <p className="text-sm text-muted">{t("look.sizeHint")}</p>
            </div>
            <fieldset className="look-set">
              <legend>{t("look.fonts")}</legend>
              <div className="look-fonts" onKeyDown={arrowing}>
                {fontSets.map((fonts) => (
                  <label key={fonts} className="look-font">
                    <input
                      type="radio"
                      name="look-fonts"
                      value={fonts}
                      checked={look.fonts === fonts}
                      aria-label={`${t(`common:fontSets.${fonts}`)}: ${t(`look.fontLines.${fonts}` as "look.fontLines.bosh")}`}
                      onChange={() =>
                        save(
                          { fonts },
                          t("look.fontsSaid", { name: t(`common:fontSets.${fonts}`), profile: profile.name }),
                        )
                      }
                    />
                    <span className="look-font-sample" data-fonts={fonts} aria-hidden="true">
                      <span className="look-font-title">{film.title ?? t("look.sampleTitle")}</span>
                      {film.meta && <span className="look-font-text">{film.meta}</span>}
                    </span>
                    <span className="look-font-name" aria-hidden="true">
                      <strong>{t(`common:fontSets.${fonts}`)}</strong>{" "}
                      {t(`look.fontLines.${fonts}` as "look.fontLines.bosh")}
                    </span>
                    <span className="look-check">
                      <Icon name="check" />
                    </span>
                  </label>
                ))}
              </div>
            </fieldset>
            <div className="flex flex-col gap-1.5">
              <Segmented<Theme>
                legend={t("look.lightOrDark")}
                value={theme}
                choices={(["system", "light", "dark"] as const).map((value) => ({
                  value,
                  label: t(`common:themes.${value}`),
                }))}
                onChange={(value) => {
                  applyTheme(value);
                }}
              />
            </div>
          </div>
          <Preview film={film} />
        </div>
        {change.error && <Problem error={asError(change.error)} />}
      </div>
    </Section>
  );
}

/** A little page in the theme: the sidebar, a title, two lines, a button and where you are. */
function SwatchPage() {
  return (
    <>
      <span className="lk-rail">
        <i />
        <i className="on" />
        <i />
      </span>
      <span className="lk-body">
        <i className="lk-title" />
        <i className="lk-text" />
        <i className="lk-text short" />
        <span className="lk-row">
          <i className="lk-btn" />
          <i className="lk-chip" />
        </span>
      </span>
    </>
  );
}

type Film = { title?: string; meta?: string; summary?: string; backdrop?: string; director?: string; watched?: number };

/**
 * The profile's own hero film, for the samples and the preview: the one it
 * was watching last, else the first on its Home with a backdrop. A limited
 * profile's comes from what it may see, as its Home does.
 */
function useFilm(): Film {
  const home = useQuery(homeQuery);
  const rows = home.data?.rows ?? [];
  const items = rows.flatMap((row) => row.items as WorkInfo[]);
  const continuing = rows.find((row) => row.kind === "continue_watching")?.items[0] as WorkInfo | undefined;
  const hero = continuing ?? items.find((w) => w.backdrop) ?? items[0];
  const detail = useQuery({ ...workQuery(hero?.id ?? ""), enabled: Boolean(hero) });
  if (!hero) return {};
  const ms = detail.data?.duration_ms ?? hero.resume?.duration_ms;
  const meta = [hero.year, ms ? duration(ms) : null, detail.data?.content_rating]
    .filter((part) => part != null && part !== "")
    .join(" · ");
  const director = detail.data?.credits.find((c) => c.role === "director")?.name;
  return {
    title: hero.title,
    meta: meta || undefined,
    summary: hero.summary ? firstSentence(hero.summary) : undefined,
    backdrop: hero.backdrop?.address ?? detail.data?.backdrop?.address,
    director,
    // How far in, when the profile is part-way through: the preview says Resume only then.
    watched: hero.resume && ms ? Math.min(1, hero.resume.position_ms / ms) : undefined,
  };
}

/** Before its full stop, a word that's cut short, not a sentence's last: "Dr", "Mrs", "J", "U.S", "vs", or German's "3". */
const CUT_SHORT =
  /(?:^|[^\p{L}\p{N}])(?:\p{Lu}|Mrs?|Ms|Drs?|Dra|St|Lt|Sgt|Cpl|Maj|Col|Gen|Adm|Capt|Cmdr|Insp|Supt|Brig|Gov|Sen|Rep|Rev|Prof|Hr|Fr|Sra?|Srta|Jr|Mt|Bros|No|Sept|vs|\p{N}{1,2}|[^\s.]+\.\S*)$/u;
/** After a stop, what doesn't start a sentence: a small letter, past any number. Georgian has no other kind. */
const GOES_ON = /^[\s\p{N}\p{P}]*(?!\p{Script=Georgian})\p{Ll}/u;

/**
 * A summary's first sentence. Our own rule in every browser: older TVs have no
 * `Intl.Segmenter`, and the others' ends one at "Dr." too. Unsure, it reads on:
 * three lines show at most.
 */
function firstSentence(summary: string): string {
  const [text] = summary.trim().split("\n", 1) as [string];
  const stops = /([.!?…؟۔।]+)(?:["'“”‘’»)\]]|\s»)*(?=\s)|[。！？]+[」』”’）]*/gu;
  for (let stop = stops.exec(text); stop; stop = stops.exec(text)) {
    const [whole, mark] = stop;
    const after = text.slice(stop.index + whole.length);
    if (mark && GOES_ON.test(after)) continue;
    if (mark === "." && CUT_SHORT.test(text.slice(0, stop.index))) continue;
    return text.slice(0, stop.index + whole.length);
  }
  return text;
}

/** A film's page in small, in the page's own theme and fonts: what Account's own page has none of. */
function Preview({ film }: { film: Film }) {
  const { t } = useTranslation(["account", "work"]);
  const title = film.title ?? t("look.sampleTitle");
  return (
    <div className="look-preview" aria-hidden="true">
      <div className="look-prev-art" style={film.backdrop ? { backgroundImage: `url("${film.backdrop}")` } : undefined}>
        <span className="look-prev-art-title">{title}</span>
        {film.watched !== undefined && (
          <span className="look-prev-bar">
            <i style={{ width: `${Math.round(film.watched * 100)}%` }} />
          </span>
        )}
      </div>
      <div className="look-prev-body">
        <p className="look-prev-title">{title}</p>
        {film.meta && <p className="look-prev-meta">{film.meta}</p>}
        {film.summary && <p className="look-prev-text">{film.summary}</p>}
        <span className="look-prev-actions">
          <span className="look-prev-btn primary">
            <Icon name="play" />
            {film.watched !== undefined ? t("look.resume") : t("look.play")}
          </span>
          <span className="look-prev-btn">{t("look.myList")}</span>
        </span>
        {film.director && <span className="look-prev-link">{film.director}</span>}
      </div>
      <p className="look-prev-cap">{t("look.previewCaption")}</p>
    </div>
  );
}

/** Arriving at /account/profile/appearance scrolls to it, once, after the page's own scroll to the top. */
function useArrivedAt() {
  const ref = useRef<HTMLDivElement>(null);
  const { pathname, key } = useLocation();
  useEffect(() => {
    if (!pathname.endsWith(`/${appearanceId}`)) return;
    const frame = requestAnimationFrame(() => {
      // Drawn afresh after a switch of profile, what that dropped is said at the top.
      if (!isDropped()) ref.current?.closest("section")?.scrollIntoView({ block: "start" });
    });
    return () => cancelAnimationFrame(frame);
  }, [pathname, key]);
  return ref;
}
