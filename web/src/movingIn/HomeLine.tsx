// Home's line while moving in from Plex (specs/moving-in.md#progress-and-the-report,
// DESIGN.md#moving-in): administrators see the move's step and a bar, with
// the way to Moving in (or why it waits, and what to do); a profile whose
// Plex history is coming sees one quiet line, and nothing of the workings.
// Its words are Home's, built in: Moving in's own come with Settings.
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import type { components } from "../schema";
import { i18n } from "../i18n";
import { buttonClass, Icon } from "../ui";

type Line = components["schemas"]["HomeLine"];

/** A step's name, as Home says it. */
function stepName(step: string): string {
  const key = `home:movingIn.steps.${step}`;
  return /^[a-z_]+$/.test(step) && i18n.exists(key)
    ? i18n.t(key as "home:movingIn.steps.backup")
    : i18n.t("home:movingIn.steps.other");
}

export function HomeMovingIn({ line }: { line: Line | null | undefined }) {
  const { t } = useTranslation("home");
  if (!line) return null;
  if (line.history_coming) {
    return (
      <section
        aria-label={t("movingIn.fromPlex")}
        className="mb-section flex items-start gap-3 rounded-lg bg-sunken px-4 py-3"
      >
        <span className="grid size-8 shrink-0 place-items-center rounded-md bg-tint-soft text-primary-soft">
          <Icon name="move" className="size-4" />
        </span>
        <p className="text-base text-ink-soft">
          <strong className="font-semibold text-ink">{t("movingIn.coming")}</strong> {t("movingIn.comingLine")}
        </p>
      </section>
    );
  }
  if (!line.step) return null;
  const done = line.steps_done ?? 0;
  const all = line.steps ?? 1;
  const waiting = line.waiting === "plex" ? "plex" : line.waiting === "sign_in" ? "signIn" : null;
  return (
    <section
      aria-labelledby="mv-home"
      className="@container mb-section flex flex-col gap-4 rounded-lg bg-sunken px-4 pt-5 pb-5"
    >
      <div className="flex items-start gap-4 @max-[34rem]:grid @max-[34rem]:grid-cols-[2.5rem_minmax(0,1fr)] @max-[34rem]:gap-3">
        <span className="grid size-10 place-items-center rounded-md bg-tint-soft text-primary-soft">
          <Icon name={waiting === "plex" ? "offline" : waiting === "signIn" ? "key" : "move"} className="size-5" />
        </span>
        <div className="min-w-0 flex-1">
          <h2 id="mv-home" className="font-display text-subheading">
            {t("movingIn.title")}
          </h2>
          <p className="mt-1 text-sm text-ink-soft">
            {waiting === "plex"
              ? t("movingIn.waitingPlex")
              : waiting === "signIn"
                ? t("movingIn.waitingSignIn")
                : t("movingIn.step", { step: stepName(line.step), at: done + 1, all })}
          </p>
        </div>
        <Link
          className={buttonClass(
            waiting === "signIn" ? "primary" : "secondary",
            "self-center @max-[34rem]:col-start-2 @max-[34rem]:justify-self-start",
          )}
          to="/settings/moving-in"
        >
          {waiting === "signIn" ? t("movingIn.signIn") : t("movingIn.see")}
        </Link>
      </div>
      {!waiting && (
        <progress
          className="scan-bar"
          max={all}
          value={done + 0.5}
          aria-label={t("movingIn.barLabel", { at: done + 1, all })}
        />
      )}
    </section>
  );
}
