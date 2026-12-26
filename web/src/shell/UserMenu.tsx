import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Link, useLocation, useNavigate } from "react-router";
import { isAdmin, type Me } from "../api";
import { BareButton, cx, Icon, Menu, menuItemClass, Problem } from "../ui";
import type { en } from "../locales/en";
import { Face } from "../signin/Face";
import { PinPad, pinRefusal, refusedWords, restingFor, typeFocus, usePinSwitch } from "../signin/pin";
import { picksQuery, useSwitchProfile, type Pick } from "../signin/session";
import { useSignOut } from "../signin/signOut";
import { setTvMode, useTvMode } from "./tv";
import { leaveThen } from "../collections/leaving";

type Role = keyof (typeof en)["common"]["roles"];

/**
 * The user menu (DESIGN.md#menus-and-dialogs), always last in the top bar:
 * who is watching, with the account's other profiles under
 * it to switch to; Account, Settings (on phones), TV mode, then Sign out.
 */
export function UserMenu({ me }: { me: Me }) {
  const navigate = useNavigate();
  const { pathname, search, hash, state } = useLocation();
  const tv = useTvMode();
  const { t, i18n } = useTranslation(["shell", "common", "profiles"]);
  const [open, setOpen] = useState(false);
  const trigger = useRef<HTMLButtonElement>(null);
  // "Switched to Alex.", said once the menu has closed.
  const [said, setSaid] = useState("");
  const picks = useQuery({ ...picksQuery, enabled: open });
  const signOut = useSignOut();
  const switched = (now: Me) => {
    setOpen(false);
    trigger.current?.focus();
    setSaid(t("profiles:switcher.switched", { name: now.profile.name }));
    // Stay on the page, unless the new profile can't see it.
    if ((pathname.startsWith("/settings") || pathname.startsWith("/activity")) && !isAdmin(now))
      navigate("/", { replace: true });
  };
  useEffect(() => {
    if (!said) return;
    const quiet = setTimeout(() => setSaid(""), 5000);
    return () => clearTimeout(quiet);
  }, [said]);
  const name = me.profile.name;
  const role = i18n.exists(`common:roles.${me.profile.role}`)
    ? t(`common:roles.${me.profile.role as Role}`)
    : me.profile.role;
  return (
    <div className="relative">
      <button
        ref={trigger}
        type="button"
        className="grid cursor-pointer place-items-center rounded-full hover:opacity-90 pointer-coarse:min-h-[44px] pointer-coarse:min-w-[44px]"
        aria-label={t("userMenuFor", { name })}
        title={name}
        aria-expanded={open}
        onClick={() => setOpen(!open)}
      >
        <Face id={me.profile.id} name={name} picture={me.profile.picture} className="size-10 text-lg" />
      </button>
      <p role="status" className="sr-only">
        {said}
      </p>
      <Menu
        label={t("userMenu")}
        open={open}
        onClose={() => setOpen(false)}
        trigger={trigger}
        className="wide:top-full wide:right-0 wide:mt-2 wide:w-72"
      >
        {/* Focus starts here, not on a profile to switch to. */}
        <div
          className="sw-choice"
          role="group"
          aria-label={t("profiles:switcher.current", { name, role })}
          aria-current="true"
          tabIndex={-1}
        >
          <Face id={me.profile.id} name={name} picture={me.profile.picture} className="sw-face" />
          <span className="flex min-w-0 flex-1 flex-col">
            <strong className="truncate text-left font-semibold" dir="auto">
              {name}
            </strong>
            <span className="text-xs text-muted">{role}</span>
          </span>
          <Icon name="check" className="size-5 shrink-0 text-primary-strong" />
        </div>
        {picks.data && <Switcher picks={picks.data} onSwitched={switched} onMore={() => setOpen(false)} />}
        <hr className="my-1 border-line" />
        <Link
          className={menuItemClass}
          to="/account"
          aria-current={pathname.startsWith("/account") ? "page" : undefined}
          onClick={() => setOpen(false)}
        >
          {t("loads.account")}
          <Icon name="right" className="ml-auto size-5 shrink-0 text-muted" />
        </Link>
        <Link className={cx(menuItemClass, "wide:hidden")} to="/settings" onClick={() => setOpen(false)}>
          {t("settings")}
          <Icon name="right" className="ml-auto size-5 shrink-0 text-muted" />
        </Link>
        {isAdmin(me) && (
          <Link className={cx(menuItemClass, "wide:hidden")} to="/activity" onClick={() => setOpen(false)}>
            {t("activity")}
            <Icon name="right" className="ml-auto size-5 shrink-0 text-muted" />
          </Link>
        )}
        <button
          type="button"
          className={cx(menuItemClass, !tv && "max-wide:hidden")}
          onClick={() => {
            setOpen(false);
            setTvMode(!tv);
            setSaid(t(tv ? "tvModeOff" : "tvModeOn"));
            // A reload must not undo the choice when the page opened with ?tv.
            const params = new URLSearchParams(search);
            if (params.has("tv")) {
              params.delete("tv");
              navigate({ pathname, search: params.toString(), hash }, { replace: true, state });
            }
            trigger.current?.focus();
          }}
        >
          {t(tv ? "exitTvMode" : "tvMode")}
          <Icon name="tv" className="ml-auto size-5 shrink-0 text-muted" />
        </button>
        <hr className="my-1 border-line" />
        <BareButton
          className={menuItemClass}
          onClick={() => leaveThen(() => signOut.mutate())}
          disabled={signOut.isPending}
        >
          {signOut.isPending ? t("signingOut") : t("signOut")}
        </BareButton>
        {signOut.error && <Problem error={signOut.error} />}
      </Menu>
    </div>
  );
}

/** The list holds four alternatives; with more, three and More, which opens "Who's watching?". */
const ROOM = 4;

/**
 * The account's other profiles, listed under the current profile,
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
    if (["needed", "gone", "stopped", "resting"].includes(refusal.kind))
      void client.invalidateQueries({ queryKey: picksQuery.queryKey });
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
  const failed =
    refusal && refusedWords(refusal, props.picks.find((p) => p.id === switching.variables?.profile)?.name ?? "");
  return (
    <div>
      <ul
        ref={list}
        className="grid gap-0.5"
        aria-label={t("switcher.label")}
        aria-busy={switching.isPending || undefined}
      >
        {shown.map((pick) => (
          <li key={pick.id}>
            <button
              type="button"
              className="sw-choice"
              aria-label={
                pick.pin_needed ? t("switcher.goLocked", { name: pick.name }) : t("switcher.go", { name: pick.name })
              }
              aria-disabled={switching.isPending || undefined}
              onClick={() => {
                if (switching.isPending) return;
                // A page with changes not saved asks before the PIN is, not after.
                leaveThen(() => (pick.pin_needed ? setAsking(pick) : switching.mutate({ profile: pick.id })));
              }}
            >
              <Face id={pick.id} name={pick.name} picture={pick.picture} lock={pick.pin_needed} className="sw-face" />
              <span className="sw-name" dir="auto">
                {pick.name}
              </span>
            </button>
          </li>
        ))}
        {more > 0 && (
          <li>
            <Link
              to="/profiles"
              className="sw-choice"
              aria-label={t("switcher.moreAll", { count: others.length + 1 })}
              onClick={props.onMore}
            >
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
    <form
      className="pin-menu gap-2 px-1 pt-1 pb-2"
      noValidate
      aria-labelledby={titleId}
      aria-busy={pin.pending || undefined}
      onSubmit={pin.submit}
    >
      <button ref={back} type="button" className="sw-back tap-room" onClick={props.onBack}>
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
          <PinPad
            size="menu"
            labelledBy={titleId}
            value={pin.pin}
            onChange={pin.setPin}
            error={pin.error}
            inputRef={pin.input}
            readOnly={pin.pending}
          />
          <button type="submit" className="sw-go" aria-disabled={pin.pending || undefined}>
            {pin.pending ? t("switcher.switching") : t("switcher.go", { name: pick.name })}
          </button>
        </>
      )}
    </form>
  );
}
