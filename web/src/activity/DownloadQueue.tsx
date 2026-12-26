// Activity's Downloads (DESIGN.md#activity, "Downloads: the queue"): every
// converted download still on the server, oldest asked first, by day:
// when it was asked, what, who, which device, and where it is. Watched,
// not changed: no actions. Its strip says how many wait, what converts,
// and the space downloads take against their budget. Asked again on the
// `activity_downloads` event, which says too as each moves on.
import { useQuery } from "@tanstack/react-query";
import { useMemo } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../api";
import { aboutLeft, ago, dayKey, size as bytesWords, timeOfDay } from "../format";
import { Face } from "../signin/Face";
import { sized } from "../pictures";
import { EmptyState, Icon, NamesLine, Problem, Skeleton } from "../ui";
import type { components } from "../schema";
import { fetchedPct, sizeWords } from "../downloads/data";
import { shortName } from "../downloads/device";
import { useDayName } from "./History";

type Queued = components["schemas"]["ActivityDownload"];

export const downloadQueueQuery = {
  queryKey: ["activity", "downloads"],
  queryFn: () => call(api.GET("/api/v1/activity/downloads")),
} as const;

/** How many are in the queue, for its tab. */
export const downloadCountQuery = {
  queryKey: ["activity", "downloads", "count"],
  queryFn: () => call(api.GET("/api/v1/activity/downloads/count")),
} as const;

export function DownloadQueue() {
  const { t } = useTranslation("activity");
  const queue = useQuery(downloadQueueQuery);
  const dayName = useDayName();
  const list = queue.data?.items;
  // By day, and each profile's devices that share a name: once per answer, not per row.
  const { days, twins } = useMemo(() => {
    const days = new Map<string, Queued[]>();
    const ids = new Map<string, Set<string>>();
    for (const d of list ?? []) {
      const day = dayKey(d.asked);
      days.set(day, [...(days.get(day) ?? []), d]);
      if (d.device) {
        const key = `${d.profile.id} ${d.device.name}`;
        ids.set(key, (ids.get(key) ?? new Set()).add(d.device.id));
      }
    }
    return { days, twins: new Set([...ids].filter(([, set]) => set.size > 1).map(([key]) => key)) };
  }, [list]);
  if (queue.error && !queue.data) return <Problem error={queue.error} retry={() => void queue.refetch()} />;
  if (!list) return <Skeleton className="h-64 w-full" />;
  if (!list.length)
    return (
      <EmptyState icon="download" title={t("queue.noneTitle")}>
        {t("queue.noneLine")}
      </EmptyState>
    );
  const converting = list.find((d) => d.state === "converting");
  const people = new Set(list.map((d) => d.profile.id)).size;
  const used = queue.data?.in_use_bytes;
  const budget = queue.data?.budget_bytes;
  // Two of one person's devices with one name are told apart by when each last opened Bosh.
  const deviceOf = (d: Queued) => {
    if (!d.device) return t("queue.deviceGone");
    return twins.has(`${d.profile.id} ${d.device.name}`)
      ? t("queue.twin", { name: d.device.name, when: dateOf(d.device.seen) })
      : d.device.name;
  };
  return (
    <div className="flex flex-col gap-section">
      <dl className="stat-strip dq-strip" aria-label={t("queue.stats")}>
        <div>
          <dt>{t("queue.inQueue")}</dt>
          <dd>
            {t("queue.downloads", { count: list.length })}
            <small>{t("queue.people", { count: people })}</small>
          </dd>
        </div>
        <div>
          <dt>{t("queue.converting")}</dt>
          <dd>
            {converting ? (
              <>
                <span className="num">{Math.floor((converting.progress ?? 0) * 100)}</span> %
                <small>
                  <NamesLine
                    text={t("queue.convertingFor", { title: converting.title, name: converting.profile.name })}
                    names={[converting.title, converting.profile.name]}
                    wraps
                  />
                </small>
              </>
            ) : (
              t("queue.noneConverting")
            )}
          </dd>
        </div>
        {used != null && budget != null && (
          <div>
            <dt>{t("queue.space")}</dt>
            <dd>
              {bytesWords(used)}
              <small>{t("queue.of", { budget: bytesWords(budget) })}</small>
            </dd>
          </div>
        )}
      </dl>
      <p className="sr-only" role="status">
        {t("queue.downloads", { count: list.length })}
      </p>
      <div>
        {[...days].map(([day, items]) => (
          <section key={day} className="hist-day" aria-labelledby={`dq-${day}`}>
            <h2 id={`dq-${day}`}>{dayName(day)}</h2>
            <ul className="hist-list">
              {items.map((d) => (
                <Row key={d.id} item={d} device={deviceOf(d)} />
              ))}
            </ul>
          </section>
        ))}
      </div>
      <p className="hist-kept">
        {t("queue.foot")}{" "}
        <Link to="/settings/playback" className="tap-line underline underline-offset-2 hover:text-ink">
          {t("queue.change")}
        </Link>
      </p>
    </div>
  );
}

const dateOf = (at: string) => {
  const ms = Date.parse(at);
  return Number.isNaN(ms) ? at : ago(ms);
};

/** A row's state in a word, and the line under it. */
function stateWords(
  t: ReturnType<typeof useTranslation<"activity">>["t"],
  d: Queued,
  device: string,
  pct: number | null,
): [string, string | null] {
  switch (d.state) {
    case "converting":
      return [t("queue.state.converting", { pct }), aboutLeft(d.left_ms)];
    case "ready":
      return [
        t("queue.state.ready"),
        d.ready ? t("queue.since", { time: timeOfDay(new Date(d.ready)), device }) : null,
      ];
    case "collecting":
      return [t("queue.state.collecting", { pct }), t("queue.to", { device })];
    case "waiting":
      return [t("queue.state.waiting", { device }), t("queue.cleared", { device })];
    default:
      return [t("queue.state.queued"), null];
  }
}

function Row({ item: d, device }: { item: Queued; device: string }) {
  const { t } = useTranslation("activity");
  const picture = d.picture;
  const short = d.device ? shortName(d.device.name) : t("queue.deviceGone");
  const about = [d.show ? d.title : null, sizeWords(d.size), d.bytes != null ? bytesWords(d.bytes) : null]
    .filter(Boolean)
    .join(" · ");
  const pct =
    d.state === "converting" ? Math.floor((d.progress ?? 0) * 100) : d.state === "collecting" ? fetchedPct(d) : null;
  const [word, line] = stateWords(t, d, short, pct);
  return (
    <li className="hist dq">
      <time dateTime={d.asked}>{timeOfDay(new Date(d.asked))}</time>
      {picture ? (
        <img className="hist-thumb" src={picture.address} {...sized(picture, "auto, 52px")} alt="" loading="lazy" />
      ) : (
        <span className="hist-thumb" aria-hidden="true" />
      )}
      <span className="hist-what">
        <strong>
          <bdi>{d.show ?? d.title}</bdi>
        </strong>
        {about && (
          <small>
            <NamesLine text={about} names={[d.title]} />
          </small>
        )}
      </span>
      <span className="hist-who">
        <Face id={d.profile.id} name={d.profile.name} picture={d.profile.picture} className="size-6 text-xs" />
        <span dir="auto">{d.profile.name}</span>
      </span>
      <span className="hist-dev dq-dev">
        <Icon name="device" className="size-4 text-muted" />
        <span>
          <NamesLine text={device} names={[d.device?.name]} wraps />
        </span>
      </span>
      <span className="dq-state">
        <b>
          <NamesLine text={word} names={[short]} wraps />
        </b>
        {pct != null && <progress className="dl-bar" max={100} value={pct} aria-label={word} />}
        {line && (
          <small>
            <NamesLine text={line} names={[short]} wraps />
          </small>
        )}
      </span>
    </li>
  );
}
