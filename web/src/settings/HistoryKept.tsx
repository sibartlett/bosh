// Settings → Server → History (specs/web.md#activity,
// specs/ops.md#history-and-the-dashboards-numbers): how long Activity's
// History keeps plays, 3 months, 1 year (the default), 2 years or
// Forever. A shorter time asks first, naming how many plays go and from
// before when; a longer one is just saved.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useState } from "react";
import { useTranslation } from "react-i18next";
import { useLocation } from "react-router";
import { historyKeptQuery, isKeep, KEEPS, shortens, type Keep } from "../activity/kept";
import { api, call } from "../api";
import { count, date } from "../format";
import { Problem, Skeleton } from "../ui";
import { AskFirst, asError, Choose, Section, useSay } from "./common";

const shortDate = (time: string) => date(new Date(time), { month: "short", day: "numeric", year: "numeric" });

export function HistoryKept() {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const kept = useQuery(historyKeptQuery);
  const [saved, setSaved] = useState(false);
  const [asking, setAsking] = useState<{ keep: Keep; plays: number | null; before: string } | null>(null);
  const save = useMutation({
    mutationFn: (keep: Keep) => call(api.PUT("/api/v1/server/history", { body: { keep } })),
    onMutate: () => setSaved(false),
    onSuccess: (answer) => {
      client.setQueryData(historyKeptQuery.queryKey, answer);
      void client.invalidateQueries({ queryKey: ["activity", "history"] });
      setAsking(null);
      setSaved(true);
      say(t("server.saidSaved"));
    },
  });
  const ask = useMutation({
    mutationFn: (keep: Keep) => call(api.GET("/api/v1/server/history/kept-out", { params: { query: { keep } } })),
    onSuccess: (answer, keep) => {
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
  const choose = (value: string) => {
    if (!isKeep(value) || !now || value === now) return;
    if (shortens(now, value)) ask.mutate(value);
    else save.mutate(value);
  };
  const keepWord = (keep: Keep) => t(`server.keeps.${keep}`);

  return (
    <Section id="server-history" title={t("server.historyTitle")} saved={saved}>
      <p className="text-base text-ink-soft">{t("server.historyLine")}</p>
      {kept.error && <Problem error={kept.error} retry={() => void kept.refetch()} />}
      {kept.isPending && <Skeleton className="h-16 w-full max-w-[22rem]" />}
      {now && (
        <div className="flex max-w-[22rem]">
          <Choose
            label={t("server.historyKeep")}
            value={save.isPending && !asking ? (save.variables ?? now) : now}
            choices={KEEPS.map((keep) => ({ value: keep, label: keepWord(keep) }))}
            disabled={ask.isPending || save.isPending}
            onChange={choose}
          />
        </div>
      )}
      {(ask.error ?? (!asking && save.error)) && <Problem error={asError(ask.error ?? save.error)} />}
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
          busy={save.isPending ? t("server.shorten", { keep: keepWord(asking.keep) }) : false}
          error={save.error}
          onConfirm={() => save.mutate(asking.keep)}
          onCancel={() => {
            setAsking(null);
            save.reset();
          }}
        >
          <p>{t(asking.plays == null ? "server.shortenAllLine" : "server.shortenLine")}</p>
        </AskFirst>
      )}
    </Section>
  );
}
