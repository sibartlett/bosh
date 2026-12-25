// Moving in again, offered where it brings something: its button, and the
// recording rules a move left waiting for Live TV once it has a guide
// (specs/moving-in.md#moving-in-again), on Moving in and on Settings →
// Live TV.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { count } from "../format";
import { guidesQuery } from "../live/data";
import { buttonClass, Icon, Notice } from "../ui";
import { area, waitingForLive, type MoveState } from "./data";
import { SignInButton } from "./MovingInArea";

/** Moving in again: straight to its page when signed in, else signing in with Plex first. */
export function MoveAgainButton({ move, kind = "primary" }: { move: MoveState; kind?: "primary" | "secondary" }) {
  const { t } = useTranslation("movingIn");
  if (move.signed_in) {
    return (
      <Link className={buttonClass(kind)} to={`${area}/again`}>
        <Icon name="move" className="size-5" />
        {t("again.button")}
      </Link>
    );
  }
  return (
    <SignInButton after="again" kind={kind}>
      {t("again.button")}
    </SignInButton>
  );
}

/** Whether a channel that's shown has a program to come, which is what a rule is made from. */
const comingUp = (guides: { items: { coming_up: boolean }[] } | undefined) =>
  Boolean(guides?.items.some((g) => g.coming_up));

/**
 * The rules a finished move left waiting for Live TV, once a guide has
 * programs for its channels; nothing while none wait.
 */
export function RulesReady({ move }: { move: MoveState | undefined }) {
  const { t } = useTranslation("movingIn");
  const waiting = move?.state === "finished" ? waitingForLive(move.run?.progress.care).length : 0;
  const guides = useQuery({
    ...guidesQuery,
    enabled: waiting > 0,
    retry: false,
    // A guide just added may still be being read: nothing says when it's done.
    refetchInterval: (q) => (q.state.data?.items.length && !comingUp(q.state.data) ? 15_000 : false),
  });
  if (!move || waiting === 0 || !comingUp(guides.data)) return null;
  return (
    <Notice
      tone="good"
      icon="record"
      title={t("done.liveReadyTitle", { count: waiting, n: count(waiting) })}
      className="max-w-[52rem]"
      action={<MoveAgainButton move={move} kind="secondary" />}
    >
      {t("done.liveReadyLine")}
    </Notice>
  );
}
