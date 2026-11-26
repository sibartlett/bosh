// What restoring shows in Settings and at a new server's first start
// (DESIGN.md#restoring): a checked backup's facts, and the steps of the
// restore, ticked as each is done, with a spinner on the one under way,
// said politely as each starts.
import { useEffect, useRef, useState, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { cx, Icon, Spinner } from "../ui";
import { andList } from "../format";
import { madeAt, type BackupFacts } from "./backups";

/** What a checked backup is: when it was made and by what, whether it opens here, and what it holds. */
/** `opens` false where the screen says so already (the first-start check). */
export function Facts({
  facts,
  className,
  opens = true,
}: {
  facts: BackupFacts;
  className?: string;
  opens?: boolean;
}) {
  const { t } = useTranslation("backups");
  const holds = [
    t("facts.accounts", { count: facts.accounts }),
    t("facts.libraries", { count: facts.libraries }),
  ];
  const rows: [string, React.ReactNode][] = [];
  if (facts.server_name) rows.push([t("facts.server"), facts.server_name]);
  rows.push([
    t("facts.made"),
    facts.version
      ? t("facts.madeBy", { when: madeAt(facts.made), version: facts.version })
      : madeAt(facts.made),
  ]);
  if (opens)
    rows.push([
      t("facts.opens"),
      <span key="opens" className="inline-flex items-start gap-1.5">
        <Icon name="check" className="mt-0.5 size-4 shrink-0 text-accent" />
        {facts.opens === "older"
          ? t("facts.opensOlder")
          : t("facts.opensCurrent")}
      </span>,
    ]);
  rows.push([
    t("facts.holds"),
    facts.keys
      ? andList([...holds, t("facts.theKeys")])
      : t("facts.holdsWithoutKeys", { things: andList(holds) }),
  ]);
  if (facts.uploads_left_out > 0)
    rows.push([
      t("facts.leftOut"),
      t("facts.uploadsLeftOut", { count: facts.uploads_left_out }),
    ]);
  return (
    <dl className={cx("grid border-t border-line text-base", className)}>
      {rows.map(([term, detail]) => (
        <div
          key={term}
          className="grid gap-x-3 gap-y-0.5 border-b border-line py-2 wide:grid-cols-[7.5rem_minmax(0,1fr)]"
        >
          <dt className="text-sm text-muted">{term}</dt>
          <dd className="m-0 text-ink">{detail}</dd>
        </div>
      ))}
    </dl>
  );
}

export type Step = { title: string; detail?: string };

/**
 * The restore's steps: those before `at` done, `at` under way, the rest to
 * come. Each is said politely as it starts; `done` past the last says
 * nothing more.
 */
export function RestoreSteps({ steps, at }: { steps: Step[]; at: number }) {
  const { t } = useTranslation("backups");
  // The live region is in the page before its words, so they're heard.
  // The step said is kept, and worded as it's drawn, so a new language
  // words it again (#206).
  const [said, setSaid] = useState<number | null>(null);
  const last = useRef(-1);
  useEffect(() => {
    if (at === last.current) return;
    last.current = at;
    if (at < steps.length) setSaid(at);
  }, [at, steps.length]);
  const saying = said === null ? undefined : steps[said];
  return (
    <>
      <ol className="mt-5 grid w-full gap-3.5">
        {steps.map((step, n) => {
          const state = n < at ? "done" : n === at ? "now" : "next";
          return (
            <li
              key={step.title}
              className={cx(
                "flex items-start gap-3",
                state === "next" ? "text-muted" : "text-ink",
              )}
            >
              {state === "done" ? (
                <Icon name="check" className="size-5 shrink-0 text-accent" />
              ) : state === "now" ? (
                <Spinner />
              ) : (
                <span
                  className="size-5 shrink-0 rounded-full border-[1.5px] border-line-control"
                  aria-hidden="true"
                />
              )}
              <span className="grid gap-0.5">
                <strong className="font-medium">
                  {step.title}
                  <span className="sr-only">
                    {state === "done"
                      ? t("steps.done")
                      : state === "now"
                        ? t("steps.now")
                        : ""}
                  </span>
                </strong>
                {state !== "next" && step.detail && (
                  <small className="text-sm text-ink-soft">{step.detail}</small>
                )}
              </span>
            </li>
          );
        })}
      </ol>
      <p className="sr-only" role="status" aria-live="polite">
        {saying ? t("steps.started", { step: saying.title }) : ""}
      </p>
    </>
  );
}

/**
 * A dialog held open while what it sent is answered: Cancel and Escape
 * wait, and if the browser shut it all the same (a second Escape), it's
 * shown again, so the answer, or what went wrong, is seen. Its `box` wraps
 * the dialog, keyed by `key`, closed with `close`.
 */
export function useHeldOpen(
  busy: boolean,
  onClose: () => void,
): { box: RefObject<HTMLDivElement | null>; key: number; close: () => void } {
  const box = useRef<HTMLDivElement>(null);
  const [key, setKey] = useState(0);
  const close = () => {
    if (!busy) {
      onClose();
      return;
    }
    requestAnimationFrame(() => {
      if (box.current?.querySelector("dialog")?.open === false)
        setKey((n) => n + 1);
    });
  };
  return { box, key, close };
}
