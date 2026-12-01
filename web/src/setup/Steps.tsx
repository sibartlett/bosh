// Setup's progress, under the logo (specs/web.md#first-run-setup): the
// steps listed, each marked done, skipped or current; on phones, "Step 3
// of 5" with the step's name and a bar. Once the owner's account exists,
// the later steps can be visited in any order, and "Finish setup later"
// goes Home.
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { cx, Icon } from "../ui";
import { count } from "../format";
import {
  finishLater,
  isLaterStep,
  stepIndex,
  stepName,
  stepRail,
  stepsFor,
  type Progress,
  type StepId,
} from "./progress";

export function Steps({ at, progress }: { at: StepId; progress: Progress | null }) {
  const { t } = useTranslation("setup");
  const steps = stepsFor(progress);
  const current = stepIndex(at, progress);
  // The account made: the later steps open.
  const opened = current >= 2;
  const state = (id: StepId, i: number): "current" | "done" | "skipped" | "" => {
    if (i === current) return "current";
    if (isLaterStep(id) && progress?.skipped.includes(id)) return "skipped";
    // The code and the account come in order, so they're done once past.
    if (i < 2 ? i < current : isLaterStep(id) && progress?.done.includes(id)) return "done";
    return "";
  };
  const now = steps[current]!;
  return (
    <nav aria-label={t("rail.label")} className="w-full">
      <p className="mx-3 mb-1.5 text-xs font-medium text-muted max-wide:hidden">{t("rail.label")}</p>
      <ol className="grid gap-1 max-wide:hidden">
        {steps.map((step, i) => {
          const marked = state(step.id, i);
          const mark = (
            <span
              className={cx(
                "grid size-6 shrink-0 place-items-center rounded-full border text-xs font-semibold tabular-nums",
                marked === "done" && "border-primary bg-primary text-on-night",
                marked === "current" && "border-current",
                marked === "skipped" && "border-dashed border-line-control text-muted",
                marked === "" && "border-line-control",
              )}
            >
              {marked === "done" ? (
                <>
                  <Icon name="check" className="size-3.5 stroke-[2.4]" />
                  <span className="sr-only">{`${t("rail.done")} `}</span>
                </>
              ) : marked === "skipped" ? (
                <>
                  <Icon name="skip" className="size-3.5 stroke-2" />
                  <span className="sr-only">{`${t("rail.skippedMark")} `}</span>
                </>
              ) : (
                count(i + 1)
              )}
            </span>
          );
          const text = (
            <span className="grid min-w-0">
              {stepRail(step.id)}
              {marked === "skipped" && (
                <span className="text-xs font-normal text-muted" aria-hidden="true">
                  {t("rail.skipped")}
                </span>
              )}
            </span>
          );
          const linked = opened && i >= 2 && i !== current;
          return (
            <li
              key={step.id}
              aria-current={marked === "current" ? "step" : undefined}
              className={cx(
                "flex items-center gap-3 rounded-sm text-base leading-snug",
                marked === "current" ? "bg-tint px-3 py-2.5 font-medium text-primary-strong" : "text-ink-soft",
                !linked && marked !== "current" && "px-3 py-2.5",
              )}
            >
              {linked ? (
                <Link
                  to={`/setup/${step.id}`}
                  className="flex min-w-0 flex-1 items-center gap-3 rounded-sm px-3 py-2.5 text-inherit no-underline hover:bg-well hover:text-ink"
                >
                  {mark} {text}
                </Link>
              ) : (
                <>
                  {mark} {text}
                </>
              )}
            </li>
          );
        })}
      </ol>
      <p className="flex flex-wrap items-center gap-3 text-sm font-medium text-ink-soft wide:hidden">
        <span>
          <Trans
            t={t}
            i18nKey="rail.stepOf"
            values={{ at: count(current + 1), all: count(steps.length) }}
            components={{ name: <span className="font-semibold text-ink">{stepName(now.id)}</span> }}
          />
        </span>
        <span className="flex flex-1 gap-1" aria-hidden="true">
          {steps.map((step, i) => {
            const marked = state(step.id, i);
            return (
              <span
                key={step.id}
                className={cx(
                  "h-1 min-w-4 flex-1 rounded-full",
                  marked === "current" || marked === "done"
                    ? "bg-primary"
                    : marked === "skipped"
                      ? "bg-line-strong"
                      : "bg-line",
                )}
              />
            );
          })}
        </span>
      </p>
      {opened && (
        <>
          <p className="mx-3 mt-4 text-sm [text-wrap:pretty] text-muted max-wide:mx-0 max-wide:mt-1.5 max-wide:text-xs">
            {t("rail.skipAny")}
          </p>
          <Link
            to="/"
            onClick={() => finishLater(true)}
            className="mx-3 mt-3 inline-block text-sm font-medium text-ink-soft max-wide:mx-0 max-wide:mt-2"
          >
            {t("rail.finishLater")}
          </Link>
        </>
      )}
    </nav>
  );
}
