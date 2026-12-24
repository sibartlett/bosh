// Setup's "Your Plex server" (specs/web.md#first-run-setup,
// specs/moving-in.md#the-steps; mockups/web/signin.html, setupScreens.plex):
// signing in with Plex, in its window or with an address and a token, and
// choosing the server. Bosh looks through it while setup goes on; what
// comes over is chosen at the end, in Settings → Moving in. Its foot
// offers Start fresh instead.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { asError } from "../settings/common";
import { choicesFor, signInQuery, type SignInState } from "../movingIn/data";
import { PlexWaiting, ServerChoice, startPlexSignIn, TokenForm } from "../movingIn/SignIn";
import { Lede, Panel, Title } from "../signin/Door";
import { Button, Icon, Notice, Problem, Skeleton } from "../ui";
import { plexPath, type Progress } from "./progress";
import type { StepProps } from "./SetupPage";

type Mode = "start" | "waiting" | "token" | "server";

export function PlexStep(props: StepProps) {
  const { t } = useTranslation(["setup", "movingIn"]);
  const client = useQueryClient();
  const sign = useQuery(signInQuery);
  const [mode, setMode] = useState<Mode>("start");
  const signIn = useMutation({
    mutationFn: startPlexSignIn,
    // Someone who went on to the token's form meanwhile stays there.
    onSuccess: () => setMode((was) => (was === "token" ? was : "waiting")),
  });
  // An address and a token choose the server as they sign in.
  const keepChoices = ({ server }: SignInState) => server && choicesFor(server.id);
  const signedIn = (state: SignInState) => setMode(state.server ? "start" : "server");
  const state = sign.data;
  const chosen = state?.signed_in ? state.server : null;
  const tokenLink = (
    <button
      type="button"
      className="tap-line cursor-pointer font-semibold text-ink-soft underline hover:text-ink"
      onClick={() => setMode("token")}
    >
      {t("plex.useToken")}
    </button>
  );
  let body;
  if (sign.isPending) body = <Skeleton className="mt-8 h-40 w-full" />;
  else if (mode === "waiting") {
    body = (
      <PlexWaiting
        className="mt-8"
        onSignedIn={(state) => {
          client.setQueryData(signInQuery.queryKey, state);
          keepChoices(state);
          signedIn(state);
        }}
        onCancel={() => setMode("start")}
        tokenLink={tokenLink}
      />
    );
  } else if (chosen && mode !== "server" && mode !== "token") {
    body = (
      <>
        <Notice
          tone="good"
          icon="move"
          title={t("plex.lookingTitle", { name: chosen.name })}
          className="mt-8"
          live={false}
        >
          {t("plex.lookingLine")}
        </Notice>
        <div className="mt-8 flex flex-wrap items-center gap-4 max-wide:gap-2">
          <Button kind="primary" className="min-h-12 px-6 text-base max-wide:w-full" onClick={props.next}>
            {t("plex.continue")}
          </Button>
          <Button kind="quiet" onClick={() => setMode("server")}>
            {t("plex.another")}
          </Button>
        </div>
      </>
    );
  } else if (state?.signed_in && (mode === "server" || mode === "start")) {
    body = (
      <div className="mt-8">
        <ServerChoice
          account={state.account}
          onChosen={props.next}
          anotherAccount={() => signIn.mutate()}
          cancel={null}
        />
      </div>
    );
  } else if (mode === "token") {
    body = (
      <div className="mt-8">
        <TokenForm
          onAnswered={keepChoices}
          onSignedIn={signedIn}
          cancel={
            <Button kind="quiet" onClick={() => setMode("start")}>
              {t("plex.withPlex")}
            </Button>
          }
        />
      </div>
    );
  } else {
    body = (
      <div className="mt-8 flex flex-wrap items-center gap-4 max-wide:gap-2">
        <Button
          kind="primary"
          icon="move"
          className="min-h-12 px-6 text-base max-wide:w-full"
          busy={signIn.isPending && t("plex.opening")}
          onClick={() => signIn.mutate()}
        >
          {t("plex.signIn")}
        </Button>
        {tokenLink}
      </div>
    );
  }
  return (
    <Panel width="wide">
      <Title>{mode === "token" ? t("movingIn:token.title") : t("plex.title")}</Title>
      <Lede>{mode === "token" ? t("movingIn:token.lede") : t("plex.lede")}</Lede>
      {props.notice}
      {sign.error && !sign.data && <Problem className="mt-6" error={sign.error} retry={() => void sign.refetch()} />}
      {signIn.error != null && <Problem className="mt-6" error={asError(signIn.error)} />}
      {body}
      <p className="mt-10 flex flex-wrap items-baseline gap-x-3 gap-y-1 border-t border-line pt-5 text-sm text-muted">
        <button
          type="button"
          className="tap-line cursor-pointer text-base font-medium text-ink-soft underline underline-offset-[.2em] hover:text-accent"
          onClick={() => props.choose(false)}
        >
          {t("plex.fresh")}
        </button>
        <span>{t("plex.freshLine")}</span>
      </p>
    </Panel>
  );
}

/** Playback's line, bringing a Plex server over: Bosh looks through it meanwhile. */
export function LookingMeanwhile({ progress }: { progress: Progress }) {
  const { t } = useTranslation("setup");
  const sign = useQuery({ ...signInQuery, enabled: plexPath(progress) });
  const server = sign.data?.signed_in ? sign.data.server : null;
  if (!plexPath(progress) || !server) return null;
  return (
    <p className="mt-6 flex items-start gap-3 rounded-md bg-sunken px-4 py-3 text-base text-ink-soft">
      <Icon name="move" className="mt-0.5 size-5 shrink-0 text-primary-soft" />
      {t("plex.meanwhile", { name: server.name })}
    </p>
  );
}
