// "Who's watching?" (DESIGN.md#the-shell; mockups/web/signin.html,
// screens.profiles and screens.pin): the account's profiles after signing
// in, when it has more than one, and whenever the person asks (More, in
// the user menu). The warmest screen: the faces centered under a soft
// light, rising in one after another. A profile whose switch asks for its
// PIN (the server says which) wears a lock, and its PIN is asked on a
// screen of its own; the main profile is never asked. The profile last
// chosen on this browser says "Last used here", kept past signing out. On a TV it takes the
// whole screen, and the remote's arrows go from face to face.
import { landing } from "../account/quickConnectLink";
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useId, useState, type CSSProperties } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useLocation, useNavigate, useParams } from "react-router";
import { api, call, type Me } from "../api";
import { leaveHere } from "../downloads/collector";
import { Button, Icon, Notice, Problem, Spinner, WindowTitle } from "../ui";
import { Door, Panel, Title } from "./Door";
import { Face } from "./Face";
import { dropLook } from "../shell/look";
import { PinPad, pinRefusal, refusedWords, restingFor, usePinSwitch } from "./pin";
import { lastUsedHere, meQuery, picksQuery, serverQuery, usedHere, useSwitchProfile, type Pick } from "./session";
import { forgetScreens } from "../screens";

export function WhoIsWatchingPage() {
  const { t } = useTranslation("profiles");
  const server = useQuery(serverQuery);
  const picks = useQuery(picksQuery);
  const navigate = useNavigate();
  const client = useQueryClient();
  // Read as the page opens, so choosing doesn't move the note.
  const [lastUsed] = useState(lastUsedHere);
  const switching = useSwitchProfile(() => navigate(landing(), { replace: true }));
  const refusal = switching.error ? pinRefusal(switching.error) : null;
  const chosen = switching.variables?.profile;
  // It asked for a PIN after all (the household changed meanwhile): its
  // lock shows once the faces are asked for again.
  useEffect(() => {
    if (!refusal || !chosen) return;
    // The faces were out of date: asked for again.
    if (["needed", "gone", "stopped", "resting"].includes(refusal.kind))
      void client.invalidateQueries({ queryKey: picksQuery.queryKey });
    if (refusal.kind === "needed") navigate(`/profiles/${chosen}`, { state: { asks: true } });
  }, [refusal?.kind, chosen]);
  const signOut = useMutation({
    mutationFn: async () => {
      // Once signed out, this account's downloads leave the browser, what was played offline sent first.
      const me = client.getQueryData<Me>(meQuery.queryKey);
      return leaveHere(me?.account.id, () => call(api.POST("/api/v1/auth/sign-out")));
    },
    onSuccess: () => {
      client.clear();
      // The screens kept for them go too (screens.ts).
      forgetScreens();
      dropLook();
      navigate("/sign-in", { replace: true });
    },
  });
  const choose = (pick: Pick) => {
    if (switching.isPending) return;
    if (pick.current) {
      usedHere(pick.id);
      return navigate(landing(), { replace: true });
    }
    if (pick.pin_needed) return navigate(`/profiles/${pick.id}`);
    switching.mutate({ profile: pick.id });
  };
  const name = server.data?.name;
  const said = refusal && refusedWords(refusal, picks.data?.find((p) => p.id === chosen)?.name ?? "");
  return (
    <Door screen="who">
      <WindowTitle title={t("who.pageTitle", { server: name || "Bosh" })} />
      <Panel width="wider" className="who mx-auto text-center">
        <Title className="text-title">{t("who.title")}</Title>
        {name && <p className="mt-2 text-muted">{t("who.on", { server: name })}</p>}
        <div role="alert" className={said || signOut.error ? "mx-auto mt-6 max-w-[28rem] text-left" : undefined}>
          {said && (
            <Notice tone="problem" title={said.title} live={false}>
              {said.more}
            </Notice>
          )}
          {signOut.error && <Problem error={signOut.error} />}
        </div>
        {picks.error && !picks.data ? (
          <Problem
            error={picks.error}
            retry={() => void picks.refetch()}
            className="mx-auto mt-8 max-w-[28rem] text-left"
          />
        ) : !picks.data ? (
          <p className="mt-10 flex justify-center" aria-busy="true">
            <Spinner />
          </p>
        ) : (
          <ul className="who-faces" aria-busy={switching.isPending || undefined}>
            {picks.data.map((pick, i) => (
              <li key={pick.id} style={{ "--i": i } as CSSProperties}>
                <button
                  type="button"
                  className="who-choice"
                  onClick={() => choose(pick)}
                  aria-disabled={switching.isPending || undefined}
                >
                  <Face
                    id={pick.id}
                    name={pick.name}
                    picture={pick.picture}
                    lock={pick.pin_needed}
                    className="who-face"
                  />
                  <span className="who-name">
                    {pick.name}
                    {pick.pin_needed && <span className="sr-only">{t("who.asksPin")}</span>}
                  </span>
                  {pick.id === lastUsed && (
                    <span className="who-note">
                      <span className="sr-only">{t("who.lastUsedSeparator")}</span>
                      {t("who.lastUsed")}
                    </span>
                  )}
                  {switching.isPending && chosen === pick.id && <Spinner />}
                </button>
              </li>
            ))}
          </ul>
        )}
        <div className="mt-10">
          <button
            type="button"
            className="cursor-pointer text-base font-medium text-primary-strong underline underline-offset-4 hover:text-accent"
            onClick={() => signOut.mutate()}
            disabled={signOut.isPending}
          >
            {signOut.isPending ? t("who.signingOut") : t("who.signOut")}
          </button>
        </div>
      </Panel>
    </Door>
  );
}

/** A profile's PIN, asked before switching to it; resting after too many wrong ones. */
export function ProfilePinPage() {
  const { id = "" } = useParams();
  const picks = useQuery(picksQuery);
  const pick = picks.data?.find((p) => p.id === id);
  // The server asked for its PIN, though the faces said it wouldn't.
  const asks = (useLocation().state as { asks?: boolean } | null)?.asks === true;
  if (picks.error && !picks.data) {
    return (
      <Door screen="pin">
        <Panel>
          <Problem error={picks.error} retry={() => void picks.refetch()} />
        </Panel>
      </Door>
    );
  }
  if (!picks.data) {
    return (
      <Door screen="pin">
        <p className="flex justify-center" aria-busy="true">
          <Spinner />
        </p>
      </Door>
    );
  }
  // Not the account's, or asks nothing: chosen from the faces.
  if (!pick || (!pick.pin_needed && !asks)) return <Navigate to="/profiles" replace />;
  return <PinScreen key={pick.id} pick={pick} main={picks.data.find((p) => p.main)} />;
}

function PinScreen({ pick, main }: { pick: Pick; main?: Pick }) {
  const { t } = useTranslation("profiles");
  const server = useQuery(serverQuery);
  const navigate = useNavigate();
  const pin = usePinSwitch(pick.id, () => navigate(landing(), { replace: true }));
  const titleId = useId();
  const back = (
    <Link
      to="/profiles"
      className="mt-8 inline-flex items-center gap-1.5 text-base font-medium text-primary-strong no-underline hover:underline"
    >
      <Icon name="left" className="size-5" />
      {t("pin.back")}
    </Link>
  );
  const head = (title: string) => (
    <div className="flex items-center gap-4">
      <Face id={pick.id} name={pick.name} picture={pick.picture} className="pin-face" />
      <Title>
        <span id={titleId}>{title}</span>
      </Title>
    </div>
  );
  const page = <WindowTitle title={t("pin.pageTitle", { server: server.data?.name || "Bosh" })} />;
  if (pin.resting !== null) {
    return (
      <Door screen="pin-resting">
        {page}
        <Panel className="pin-screen">
          {head(t("pin.restingTitle", { name: pick.name }))}
          <p className="mt-4 max-w-[34rem] text-lg [text-wrap:pretty] text-ink-soft">
            {t("pin.resting")} {restingFor(pin.resting)} {t("pin.orAnother")}
          </p>
          <div className="mt-8">
            <Link
              to="/profiles"
              className="inline-flex min-h-12 items-center rounded-full border border-line-control bg-raised px-6 text-base font-semibold text-ink no-underline hover:bg-well"
            >
              {t("pin.back")}
            </Link>
          </div>
        </Panel>
      </Door>
    );
  }
  if (pin.stopped) {
    return (
      <Door screen="pin-stopped">
        {page}
        <Panel className="pin-screen">
          {head(t("pin.stoppedTitle", { name: pick.name }))}
          <p className="mt-4 max-w-[34rem] text-lg [text-wrap:pretty] text-ink-soft">
            {t("pin.stopped")} {main && main.id !== pick.id && t("pin.stoppedWho", { main: main.name })}
          </p>
          {back}
        </Panel>
      </Door>
    );
  }
  return (
    <Door screen="pin">
      {page}
      <Panel className="pin-screen">
        {head(t("pin.title", { name: pick.name }))}
        <form onSubmit={pin.submit} noValidate aria-busy={pin.pending || undefined} className="mt-8">
          <PinPad
            size="page"
            label={t("pin.label")}
            labelledBy={titleId}
            autoFocus
            value={pin.pin}
            onChange={pin.setPin}
            error={pin.error}
            inputRef={pin.input}
            readOnly={pin.pending}
          />
          <div className="mt-8">
            <Button
              type="submit"
              kind="primary"
              busy={pin.pending && t("pin.checking")}
              className="min-h-12 px-6 text-base max-wide:w-full"
            >
              {t("pin.continue")}
            </Button>
          </div>
        </form>
        {back}
      </Panel>
    </Door>
  );
}
