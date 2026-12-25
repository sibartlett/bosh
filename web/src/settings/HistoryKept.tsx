// Settings → Server → History (specs/web.md#activity,
// specs/ops.md#history-and-the-dashboards-numbers): how long Activity's
// History keeps plays, 3 months, 1 year (the default), 2 years or
// Forever. A shorter time asks first, naming how many plays go and from
// before when; a longer one is just saved.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation } from "react-router";
import { historyKeptQuery, isKeep, KEEPS, shortens, type Keep } from "../activity/kept";
import { api, call } from "../api";
import { count, date } from "../format";
import { AskFirst, Problem, Skeleton } from "../ui";
import { asError, Choose, Section, useSaving } from "./common";

const shortDate = (time: string) => date(new Date(time), { month: "short", day: "numeric", year: "numeric" });

export function HistoryKept() {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const kept = useQuery(historyKeptQuery);
  const [asking, setAsking] = useState<{ keep: Keep; plays: number | null; before: string } | null>(null);
  const save = useSaving({
    scope: { id: "history-kept" },
    mutationFn: (keep: Keep) => call(api.PUT("/api/v1/server/history", { body: { keep } })),
    said: (answer, keep) => {
      client.setQueryData(historyKeptQuery.queryKey, answer);
      void client.invalidateQueries({ queryKey: ["activity", "history"] });
      // Not a question about one chosen since.
      setAsking((asked) => (asked?.keep === keep ? null : asked));
      return t("server.saidSaved");
    },
  });
  /** The last chosen: what one chosen before it would remove no longer matters. */
  const last = useRef<Keep | null>(null);
  const ask = useMutation({
    mutationFn: (keep: Keep) => call(api.GET("/api/v1/server/history/kept-out", { params: { query: { keep } } })),
    onSuccess: (answer, keep) => {
      if (keep !== last.current) return;
      // Asked twice about the same time, it's one question.
      last.current = null;
      ask.reset();
      if (answer.any && answer.before) setAsking({ keep, plays: answer.plays ?? null, before: answer.before });
      else save.mutate(keep);
    },
  });

  // History's foot links here: once it's drawn, it's brought into view.
  const { hash } = useLocation();
  const shown = Boolean(kept.data);
  useEffect(() => {
    if (shown && hash === "#server-history")
      document.getElementById("server-history")?.scrollIntoView?.({ block: "start" });
  }, [shown, hash]);

  const now = kept.data && isKeep(kept.data.keep) ? kept.data.keep : null;
  // What it's kept for once all chosen so far is saved: another choice, made meanwhile, starts from it.
  const saving = save.isPending ? save.variables : now;
  const choose = (value: string) => {
    if (!isKeep(value) || !saving) return;
    last.current = value;
    ask.reset();
    // One refused before is read by now.
    if (save.error) save.reset();
    if (value === saving) return;
    if (shortens(saving, value)) ask.mutate(value);
    else save.mutate(value);
  };
  // The save under way, or refused, is the one asked about.
  const confirmed = asking !== null && save.variables === asking.keep;
  const keepWord = (keep: Keep) => t(`server.keeps.${keep}`);

  return (
    <Section id="server-history" title={t("server.historyTitle")} saved={save.saved}>
      <p className="text-base text-ink-soft">{t("server.historyLine")}</p>
      {kept.error && <Problem error={kept.error} retry={() => void kept.refetch()} />}
      {kept.isPending && <Skeleton className="h-16 w-full max-w-[22rem]" />}
      {now && (
        <div className="flex max-w-[22rem]">
          <Choose
            label={t("server.historyKeep")}
            value={ask.isPending ? ask.variables : (saving ?? now)}
            choices={KEEPS.map((keep) => ({ value: keep, label: keepWord(keep) }))}
            onChange={choose}
          />
        </div>
      )}
      {(ask.error ?? (!confirmed && save.error)) && <Problem error={asError(ask.error ?? save.error)} />}
      {asking && (
        <AskFirst
          title={
            asking.plays == null
              ? t("server.shortenAllTitle", { date: shortDate(asking.before) })
              : t("server.shortenTitle", {
                  count: asking.plays,
                  shown: count(asking.plays),
                  date: shortDate(asking.before),
                })
          }
          confirm={t("server.shorten", { keep: keepWord(asking.keep) })}
          busy={confirmed && save.isPending ? t("server.shorten", { keep: keepWord(asking.keep) }) : false}
          error={confirmed ? save.error : null}
          onConfirm={() => save.mutate(asking.keep)}
          onCancel={() => {
            setAsking(null);
            if (confirmed) save.reset();
          }}
        >
          <p>{t(asking.plays == null ? "server.shortenAllLine" : "server.shortenLine")}</p>
        </AskFirst>
      )}
    </Section>
  );
}
