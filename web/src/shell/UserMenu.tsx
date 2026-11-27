import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useNavigate } from "react-router";
import { api, call, type Me } from "../api";
import { cx, Icon, Menu, menuItemClass, Problem } from "../ui";
import type { en } from "../locales/en";
import { Face } from "../signin/Face";
import { PinPad, pinRefusal, refusedWords, restingFor, typeFocus, usePinSwitch } from "../signin/pin";
import { picksQuery, useSwitchProfile, type Pick } from "../signin/session";
import { dropLook, known } from "./look";
import { applyTheme, themes, useTheme } from "./theme";

type Role = keyof (typeof en)["common"]["roles"];

/**
 * The user menu (DESIGN.md#menus-and-dialogs), always last in the top bar:
 * who you are, opening Account, with the account's other profiles under
 * it to switch to; Activity (for administrators), Settings (on phones), Light or dark (this browser's)
 * and the profile's Theme and fonts; then Sign out.
 */
export function UserMenu({ me }: { me: Me }) {
  const client = useQueryClient();
  const navigate = useNavigate();
  const { pathname } = useLocation();
  const { t, i18n } = useTranslation(["shell", "common", "profiles"]);
  const [open, setOpen] = useState(false);
  const theme = useTheme();
  const trigger = useRef<HTMLButtonElement>(null);
  const themeLabel = useId();
  // "Switched to Alex.", said once the menu has closed.
  const [said, setSaid] = useState("");
  const picks = useQuery({ ...picksQuery, enabled: open });
  const admin = me.profile.role !== "member";
  const playing = useQuery({ ...playingQuery, enabled: open && admin });
  const mine = picks.data?.find((p) => p.current);
  const signOut = useMutation({
    mutationFn: () => call(api.POST("/api/v1/auth/sign-out")),
    onSuccess: () => {
      client.clear();
      dropLook();
      navigate("/sign-in", { replace: true });
    },
  });
  const switched = (now: Me) => {
    setOpen(false);
    trigger.current?.focus();
    setSaid(t("profiles:switcher.switched", { name: now.profile.name }));
    // Stay on the page, unless the new profile can't see it.
    if ((pathname.startsWith("/settings") || pathname.startsWith("/activity")) && now.profile.role === "member") navigate("/", { replace: true });
  };
  useEffect(() => {
    if (!said) return;
    const quiet = setTimeout(() => setSaid(""), 5000);
    return () => clearTimeout(quiet);
  }, [said]);
  const name = me.profile.name;
  const look = known(me.profile.appearance);
  return (
    <div className="relative">
      <button
        ref={trigger}
        type="button"
        className="grid cursor-pointer place-items-center rounded-full hover:opacity-90"
        aria-label={t("userMenuFor", { name })}
        title={name}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <Face id={me.profile.id} name={name} className="size-10 text-lg" />
      </button>
      <p role="status" className="sr-only">
        {said}
      </p>
      <Menu label={t("userMenu")} open={open} onClose={() => setOpen(false)} trigger={trigger} className="wide:top-full wide:right-0 wide:mt-2 wide:w-72">
        {/* Who you are: the whole row opens Account. */}
        <Link to="/account" onClick={() => setOpen(false)} className="flex items-center gap-3 rounded-md px-2 py-2 text-ink no-underline hover:bg-well">
          <Face id={me.profile.id} name={name} picture={mine?.picture} className="size-11 text-xl" />
          <span className="flex min-w-0 flex-1 flex-col">
            <strong className="truncate font-semibold">
              <span className="sr-only">{t("accountOf")}</span>
              {name}
            </strong>
            <span className="text-sm text-muted">{i18n.exists(`common:roles.${me.profile.role}`) ? t(`common:roles.${me.profile.role as Role}`) : me.profile.role}</span>
          </span>
          <Icon name="right" className="size-5 shrink-0 text-muted" />
        </Link>
        {picks.data && <Switcher picks={picks.data} onSwitched={switched} onMore={() => setOpen(false)} />}
        <hr className="my-1 border-line" />
        {/* Activity, for administrators, with what's playing once administration is confirmed. */}
        {admin && (
          <Link
            className={cx(menuItemClass, "group")}
            to="/activity"
            aria-current={pathname.startsWith("/activity") ? "page" : undefined}
            onClick={() => setOpen(false)}
          >
            <span className="shrink-0">{t("activity")}</span>
            {!!playing.data && <span className="ml-auto text-xs text-muted">{t("activityPlaying", { count: playing.data })}</span>}
            <Icon name="right" className={cx("size-5 shrink-0 text-muted", !playing.data && "ml-auto")} />
          </Link>
        )}
        <Link className={cx(menuItemClass, "wide:hidden")} to="/settings" onClick={() => setOpen(false)}>
          <Icon name="settings" className="size-5" />
          {t("settings")}
        </Link>
        <div className="flex min-h-11 items-center justify-between gap-3 px-3" role="radiogroup" aria-labelledby={themeLabel}>
          <span id={themeLabel} className="text-base">
            {t("lightOrDark")}
          </span>
          <span className="flex rounded-md bg-well p-0.5">
            {themes.map(([value, icon]) => (
              <button
                key={value}
                type="button"
                role="radio"
                aria-checked={theme === value}
                aria-label={t(`common:themes.${value}`)}
                title={t(`common:themes.${value}`)}
                className="grid size-9 cursor-pointer place-items-center rounded-sm text-ink-soft aria-checked:border aria-checked:border-line-control aria-checked:bg-raised aria-checked:text-primary-strong aria-checked:shadow-xs"
                onClick={() => {
                  applyTheme(value);
                }}
              >
                <Icon name={icon} className="size-5" />
              </button>
            ))}
          </span>
        </div>
        {/* The profile's theme and fonts, as chosen; the text size is there too, left out to keep this one short line. */}
        <Link className={cx(menuItemClass, "group")} to="/account/profile/appearance" onClick={() => setOpen(false)}>
          <span className="shrink-0 whitespace-nowrap">{t("themeAndFonts")}</span>
          <span className="ml-auto min-w-0 text-end text-xs text-muted">
            {t("themeAndFontsNow", { theme: t(`common:palettes.${look.theme}`), fonts: t(`common:fontSets.${look.fonts}`) })}
          </span>
          <Icon name="right" className="size-5 shrink-0 text-muted transition-transform group-hover:translate-x-0.5 group-hover:text-ink" />
        </Link>
        <hr className="my-1 border-line" />
        <button type="button" className={menuItemClass} onClick={() => signOut.mutate()} disabled={signOut.isPending}>
          {signOut.isPending ? t("signingOut") : t("signOut")}
        </button>
        {signOut.error && <Problem error={signOut.error} />}
      </Menu>
    </div>
  );
}

/**
 * How many sessions Activity shows, for its row: asked without Confirm
 * it's you (straight through `fetch`, not `api`), so opening the menu
 * never asks for the password; unconfirmed, there's no count.
 */
const playingQuery = {
  queryKey: ["activity", "sessions", "count"],
  queryFn: async (): Promise<number> => {
    const response = await globalThis.fetch("/api/v1/activity/sessions", { headers: { "X-Requested-With": "web" }, credentials: "same-origin" });
    if (!response.ok) return 0;
    const body = (await response.json()) as { items?: unknown[] };
    return Array.isArray(body.items) ? body.items.length : 0;
  },
} as const;

/** The row holds four; with more, three and More, which opens "Who's watching?". */
const ROOM = 4;

/**
 * The account's other profiles, smaller and quieter under who you are,
 * each a "Switch to …" button; a lock where switching asks for a PIN,
 * which is asked here, in place of the row. Closing the menu drops it.
 */
function Switcher(props: { picks: Pick[]; onSwitched: (me: Me) => void; onMore: () => void }) {
  const { t } = useTranslation("profiles");
  const client = useQueryClient();
  const [asking, setAsking] = useState<Pick | null>(null);
  const list = useRef<HTMLUListElement>(null);
  const switching = useSwitchProfile(props.onSwitched);
  const refusal = switching.error ? pinRefusal(switching.error) : null;
  // It asks for a PIN after all.
  useEffect(() => {
    const chosen = props.picks.find((p) => p.id === switching.variables?.profile);
    if (!refusal || !chosen) return;
    // The faces were out of date: asked for again.
    if (["needed", "gone", "stopped", "resting"].includes(refusal.kind)) void client.invalidateQueries({ queryKey: picksQuery.queryKey });
    if (refusal.kind === "needed") setAsking(chosen);
  }, [switching.error]);
  const others = props.picks.filter((p) => !p.current);
  // What went wrong is said, though the profile it was about has gone.
  if (!others.length && !refusal) return null;
  if (asking) {
    return (
      <AskPin
        pick={asking}
        main={props.picks.find((p) => p.main)}
        onSwitched={props.onSwitched}
        onBack={() => {
          setAsking(null);
          switching.reset();
          requestAnimationFrame(() => list.current?.querySelector("button")?.focus());
        }}
      />
    );
  }
  const more = others.length > ROOM ? others.length - (ROOM - 1) : 0;
  const shown = more ? others.slice(0, ROOM - 1) : others;
  const failed = refusal && refusedWords(refusal, props.picks.find((p) => p.id === switching.variables?.profile)?.name ?? "");
  return (
    <div className="px-1 pb-1">
      <ul ref={list} className="flex flex-wrap gap-1" aria-label={t("switcher.label")} aria-busy={switching.isPending || undefined}>
        {shown.map((pick) => (
          <li key={pick.id}>
            <button
              type="button"
              className="sw-choice"
              aria-label={pick.pin_needed ? t("switcher.goLocked", { name: pick.name }) : t("switcher.go", { name: pick.name })}
              aria-disabled={switching.isPending || undefined}
              onClick={() => {
                if (switching.isPending) return;
                if (pick.pin_needed) return setAsking(pick);
                switching.mutate({ profile: pick.id });
              }}
            >
              <Face id={pick.id} name={pick.name} picture={pick.picture} lock={pick.pin_needed} className="sw-face" />
              <span className="sw-name">{pick.name}</span>
            </button>
          </li>
        ))}
        {more > 0 && (
          <li>
            <Link to="/profiles" className="sw-choice" aria-label={t("switcher.moreAll", { count: others.length + 1 })} onClick={props.onMore}>
              <span className="sw-face sw-more" aria-hidden="true">
                +{more}
              </span>
              <span className="sw-name">{t("switcher.more")}</span>
            </Link>
          </li>
        )}
      </ul>
      <div role="alert">
        {failed && (
          <p className="px-2 pt-1 text-sm text-ink-soft">
            <strong className="block font-semibold text-danger">{failed.title}</strong>
            {failed.more}
          </p>
        )}
      </div>
    </div>
  );
}

/** A profile's PIN, asked in the menu: Back, the field and the number pad. */
function AskPin(props: { pick: Pick; main?: Pick; onSwitched: (me: Me) => void; onBack: () => void }) {
  const { t } = useTranslation("profiles");
  const { pick } = props;
  const pin = usePinSwitch(pick.id, props.onSwitched);
  const titleId = useId();
  const back = useRef<HTMLButtonElement>(null);
  // Into the form, wherever focus was (the face chosen has gone).
  useEffect(() => {
    if (!typeFocus(pin.input.current)) back.current?.focus();
  }, []);
  return (
    <form className="pin-menu gap-2 px-1 pt-1 pb-2" noValidate aria-labelledby={titleId} aria-busy={pin.pending || undefined} onSubmit={pin.submit}>
      <button ref={back} type="button" className="sw-back" onClick={props.onBack}>
        <Icon name="left" className="size-4" />
        {t("switcher.back")}
      </button>
      <div className="flex items-center gap-2.5">
        <Face id={pick.id} name={pick.name} picture={pick.picture} className="size-[30px] text-[15px]" />
        <strong id={titleId} className="font-medium">
          {t("switcher.pinOf", { name: pick.name })}
        </strong>
      </div>
      {pin.resting !== null ? (
        <p role="alert" className="max-w-[15rem] text-center text-sm text-ink-soft">
          <strong className="block font-semibold text-ink">{t("pin.restingTitle", { name: pick.name })}</strong>
          {t("pin.resting")} {restingFor(pin.resting)}
        </p>
      ) : pin.stopped ? (
        <p role="alert" className="max-w-[15rem] text-center text-sm text-ink-soft">
          <strong className="block font-semibold text-ink">{t("pin.stoppedTitle", { name: pick.name })}</strong>
          {t("pin.stopped")} {props.main && props.main.id !== pick.id && t("pin.stoppedWho", { main: props.main.name })}
        </p>
      ) : (
        <>
          <PinPad size="menu" labelledBy={titleId} value={pin.pin} onChange={pin.setPin} error={pin.error} inputRef={pin.input} readOnly={pin.pending} />
          <button type="submit" className="sw-go" aria-disabled={pin.pending || undefined}>
            {pin.pending ? t("switcher.switching") : t("switcher.go", { name: pick.name })}
          </button>
        </>
      )}
    </form>
  );
}
