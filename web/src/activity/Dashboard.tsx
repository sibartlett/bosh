// Activity → Dashboard (specs/web.md#activity, DESIGN.md#activity): over
// the last 24 hours (by hour), 7 days or 30 days (by day), sessions by
// how they play, the transcoder's video conversions against its limit,
// memory, what Bosh sent at home and away beside who it's sending to now,
// and the processor, the computer's and Bosh's; then free space, a row per
// disk; then what comes later. The server's numbers are the whole
// machine's, whoever is looking; who it's sending to names only the
// profiles Activity shows the viewer.
import { useQuery } from "@tanstack/react-query";
import { Trans, useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { Segmented } from "../account/parts";
import { andList, count, date, decimal, duration, size } from "../format";
import { locale, t as word } from "../i18n";
import { PlaceLine, placeName, PlacesCredit, type Place } from "../places";
import { Icon, LaterBox, Notice, Problem, Skeleton } from "../ui";
import { ChartCard, type Series } from "./Chart";
import { knownZone } from "./work";
import {
  dashboardQuery,
  deviceWords,
  mbpsOf,
  RANGES,
  sendingQuery,
  serverQuery,
  timeOf,
  type Bucket,
  type Dashboard as DashboardData,
  type Disk,
  type Range,
  type Sending,
} from "./data";

const b = { b: <b /> };

function isRange(value: string | null): value is Range {
  return (RANGES as readonly string[]).includes(value ?? "");
}

/** A share, 0 to 100, as the language writes a percentage. */
export function percent(value: number): string {
  return (value / 100).toLocaleString(locale(), { style: "percent", maximumFractionDigits: 0 });
}

/** Gigabytes, for memory's axis and figures. */
function gigabytes(value: number): string {
  return word("common:size.gb", { n: decimal(value, Number.isInteger(value) || value >= 10 ? 0 : 1) });
}

/** Megabytes, for a network that sent little. */
function megabytes(value: number): string {
  return word("common:size.mb", { n: decimal(value, Number.isInteger(value) || value >= 10 ? 0 : 1) });
}

/** An amount sent in the unit that suits it, as memory's are said: a
 * quiet hour beside a busy one isn't 0.0 GB. */
function sent(bytes: number): string {
  // Rounded first, so 999.6 MB is 1 GB, not 1,000 MB.
  if (round(bytes / 1e6) >= 1000) return gigabytes(round(bytes / 1e9));
  if (round(bytes / 1e3) >= 1000) return megabytes(round(bytes / 1e6));
  return size(bytes);
}

function average(values: (number | null | undefined)[]): number | null {
  const known = values.filter((v): v is number => v != null);
  return known.length ? known.reduce((sum, v) => sum + v, 0) / known.length : null;
}

/** Each bucket's label on the axis, and its name in the tip and the table. */
function labelsOf(
  buckets: Bucket[],
  range: Range,
  now: string,
  thisHour: string,
  timeZone: string | undefined,
): { labels: string[]; heads: string[] } {
  const last = buckets.length - 1;
  if (range === "24h") {
    const hours = buckets.map((bucket) => date(new Date(bucket.start), { hour: "numeric", timeZone }));
    return {
      labels: hours.map((h, i) => (i === last ? now : h)),
      heads: hours.map((h, i) => (i === last ? thisHour : h)),
    };
  }
  const labels = buckets.map((bucket) =>
    date(
      new Date(bucket.start),
      range === "7d" ? { weekday: "short", timeZone } : { month: "short", day: "numeric", timeZone },
    ),
  );
  const heads = buckets.map((bucket) =>
    date(new Date(bucket.start), { weekday: "long", month: "short", day: "numeric", timeZone }),
  );
  return { labels, heads };
}

export function Dashboard() {
  const { t } = useTranslation("activity");
  const [params, setParams] = useSearchParams();
  const asked = params.get("range");
  const range: Range = isRange(asked) ? asked : "24h";
  const dashboard = useQuery(dashboardQuery(range));
  const server = useQuery(serverQuery);
  return (
    <div className="flex flex-col gap-4">
      <div className="dash-head">
        <Segmented
          legend={t("dashboard.over")}
          quietLegend
          value={range}
          choices={RANGES.map((value) => ({
            value,
            label: t(`dashboard.ranges.${value}`),
            spoken: t(`dashboard.spoken.${value}`),
          }))}
          onChange={(value) => setParams(value === "24h" ? {} : { range: value }, { replace: true })}
        />
      </div>
      {dashboard.error && <Problem error={dashboard.error} retry={() => void dashboard.refetch()} />}
      {dashboard.isPending && (
        <div className="dash-grid">
          <Skeleton className="wide h-80 rounded-lg" />
          <Skeleton className="h-72 rounded-lg" />
          <Skeleton className="h-72 rounded-lg" />
        </div>
      )}
      <LowDisks disks={server.data?.disks} />
      {dashboard.data && (
        <Charts data={dashboard.data} range={range} disks={server.data?.disks} disksError={server.error} />
      )}
      <Later />
    </div>
  );
}

function Charts({
  data,
  range,
  disks,
  disksError,
}: {
  data: DashboardData;
  range: Range;
  disks?: Disk[];
  disksError: Error | null;
}) {
  const { t } = useTranslation("activity");
  const buckets = data.buckets;
  const by = range === "24h" ? "hour" : "day";
  // The buckets are the server's hours and days, so they're named in its zone.
  const timeZone = knownZone(data.time_zone);
  const { labels, heads } = labelsOf(buckets, range, t("dashboard.now"), t("dashboard.thisHour"), timeZone);
  const spokenRange = t(`dashboard.spoken.${range}`);
  const counted = (v: number) => decimal(v, 0);

  // Sessions by how they play.
  const direct = buckets.map((x) => x.plays.direct);
  const streamed = buckets.map((x) => x.plays.streamed);
  const video = buckets.map((x) => x.plays.video);
  const totals = buckets.map((_, i) => (direct[i] ?? 0) + (streamed[i] ?? 0) + (video[i] ?? 0));
  const busiest = totals.reduce((best, v, i) => (v > (totals[best] ?? 0) ? i : best), 0);
  const played = totals.some((v) => v > 0);
  const busiestStart = buckets[busiest]?.start;
  const busiestWhen = !busiestStart
    ? ""
    : range === "24h"
      ? date(new Date(busiestStart), { hour: "numeric", timeZone })
      : heads[busiest];
  const stacks: Series[] = [
    { name: t("dashboard.streams.direct"), values: direct, key: "k-1" },
    { name: t("dashboard.streams.streamed"), values: streamed, key: "k-2" },
    { name: t("dashboard.streams.video"), values: video, key: "k-3" },
  ];

  // The transcoder's video conversions.
  const conversions = buckets.map((x) => x.video_conversions);
  const most = Math.max(0, ...conversions);
  const limit = data.video_limit ?? null;
  const conversionLine = !most ? (
    t("dashboard.conversions.none")
  ) : (
    <>
      {limit != null ? (
        data.minutes_at_limit > 0 ? (
          <Trans
            t={t}
            i18nKey="dashboard.conversions.atLimit"
            values={{ limit, duration: duration(data.minutes_at_limit * 60_000) }}
            components={b}
          />
        ) : (
          <Trans t={t} i18nKey="dashboard.conversions.underLimit" values={{ limit }} components={b} />
        )
      ) : (
        <Trans t={t} i18nKey="dashboard.conversions.most" values={{ count: most }} components={b} />
      )}{" "}
      {data.hardware_share != null && (
        <Trans
          t={t}
          i18nKey="dashboard.conversions.hardware"
          values={{ share: percent(data.hardware_share * 100) }}
          components={b}
        />
      )}
    </>
  );

  // Memory, in gigabytes; and the processor, as a share of every core.
  const gb = (v: number | null | undefined) => (v == null ? null : v / 1e9);
  const memoryUsed = buckets.map((x) => gb(x.memory_used));
  const memoryBosh = buckets.map((x) => gb(x.memory_bosh));
  const memoryTotal = Math.max(0, ...buckets.map((x) => gb(x.memory_total) ?? 0));
  const cpuComputer = buckets.map((x) => x.cpu_computer ?? null);
  const cpuBosh = buckets.map((x) => x.cpu_bosh ?? null);
  const sampled = cpuComputer.some((v) => v != null);
  // What Bosh sent, at home and away: gigabytes, or megabytes while the
  // most in a bucket is under one.
  const sentHome = buckets.map((x) => x.sent_home ?? null);
  const sentAway = buckets.map((x) => x.sent_away ?? null);
  const sentTotals = buckets.map((_, i) => (sentHome[i] ?? 0) + (sentAway[i] ?? 0));
  const sentMost = Math.max(0, ...sentTotals);
  // As sent() says it: 999.6 MB is 1 GB.
  const inGb = round(sentMost / 1e6) >= 1000;
  const unit = inGb ? 1e9 : 1e6;
  // The axis in one unit; each amount in its own.
  const sentTick = inGb ? gigabytes : megabytes;
  const sentFormat = (v: number) => (v === 0 ? sentTick(0) : sent(v * unit));
  const sentBusiest = sentTotals.indexOf(sentMost);
  const sentAll = sentTotals.reduce((sum, v) => sum + v, 0);
  const awayAll = sentAway.reduce<number>((sum, v) => sum + (v ?? 0), 0);
  const sentStart = buckets[sentBusiest]?.start;
  const sentWhen = !sentStart
    ? ""
    : range === "24h"
      ? date(new Date(sentStart), { hour: "numeric", timeZone })
      : heads[sentBusiest];
  const inUnit = (values: (number | null)[]) => values.map((v) => (v == null ? null : v / unit));
  // Buckets before Bosh counted have no column, as one that sent nothing:
  // said where the server says the range has minutes from before it (Bosh
  // ran then, counting nothing), to the minute in hours, as its hour may
  // be counted in part.
  const countedFrom = data.sent_since;
  const countedAt = countedFrom ? Date.parse(countedFrom) : NaN;
  const countedIn = buckets.reduce((found, x, i) => (Date.parse(x.start) <= countedAt ? i : found), -1);
  const countedWhen = !countedFrom
    ? ""
    : range === "24h"
      ? date(new Date(countedFrom), { hour: "numeric", minute: "2-digit", timeZone })
      : (heads[Math.max(0, countedIn)] ?? "");
  const usedAverage = average(memoryUsed);
  const boshMemoryAverage = average(memoryBosh);
  const cpuAverage = average(cpuComputer);
  const boshCpuAverage = average(cpuBosh);

  return (
    <div className="dash-grid">
      <ChartCard
        id="streams"
        wide
        title={t("dashboard.streams.title")}
        summary={
          played ? (
            <Trans
              t={t}
              i18nKey={range === "24h" ? "dashboard.streams.busiestHour" : "dashboard.streams.busiestDay"}
              values={{ when: busiestWhen, count: totals[busiest] }}
              components={b}
            />
          ) : (
            t("dashboard.nothingYet")
          )
        }
        labels={labels}
        heads={heads}
        by={by}
        stacks={stacks}
        max={Math.max(4, ...totals)}
        format={counted}
        spoken={t("dashboard.streams.spoken", { range: spokenRange })}
      />
      <ChartCard
        id="conversions"
        title={t("dashboard.conversions.title")}
        summary={conversionLine}
        labels={labels}
        heads={heads}
        by={by}
        line={{ name: t("dashboard.conversions.series"), values: conversions, key: "line" }}
        max={Math.max(4, most, (limit ?? 0) + 1)}
        limit={limit != null ? { value: limit, label: t("dashboard.conversions.limit", { limit }) } : undefined}
        format={counted}
        spoken={
          limit != null
            ? t("dashboard.conversions.spokenLimit", { range: spokenRange, limit })
            : t("dashboard.conversions.spoken", { range: spokenRange })
        }
      />
      <ChartCard
        id="memory"
        title={t("dashboard.memory.title")}
        summary={
          usedAverage != null && boshMemoryAverage != null ? (
            <Trans
              t={t}
              i18nKey="dashboard.memory.averaged"
              values={{
                bosh: gigabytes(round(boshMemoryAverage)),
                computer: gigabytes(round(usedAverage)),
                total: gigabytes(round(memoryTotal)),
              }}
              components={b}
            />
          ) : (
            t("dashboard.noSamples")
          )
        }
        labels={labels}
        heads={heads}
        by={by}
        area={{ name: t("dashboard.memory.computer"), values: memoryUsed, key: "k-host" }}
        line={{ name: t("dashboard.memory.bosh"), values: memoryBosh, key: "line" }}
        max={Math.max(1, memoryTotal)}
        limit={
          memoryTotal > 0
            ? { value: memoryTotal, label: t("dashboard.memory.inAll", { total: gigabytes(round(memoryTotal)) }) }
            : undefined
        }
        format={gigabytes}
        spoken={t("dashboard.memory.spoken", { range: spokenRange })}
      />
      <ChartCard
        id="network"
        title={t("dashboard.network.title")}
        summary={
          sentAll > 0 ? (
            <>
              <Trans
                t={t}
                i18nKey={range === "24h" ? "dashboard.network.busiestHour" : "dashboard.network.busiestDay"}
                values={{ when: sentWhen, amount: sent(sentMost), share: percent((awayAll / sentAll) * 100) }}
                components={b}
              />
              {countedFrom && (
                <>
                  {" "}
                  <Trans
                    t={t}
                    i18nKey={range === "24h" ? "dashboard.network.sinceHour" : "dashboard.network.sinceDay"}
                    values={{ when: countedWhen }}
                    components={b}
                  />
                </>
              )}
            </>
          ) : (
            t("dashboard.network.none")
          )
        }
        labels={labels}
        heads={heads}
        by={by}
        stacks={[
          { name: t("dashboard.network.home"), values: inUnit(sentHome), key: "k-1" },
          { name: t("dashboard.network.away"), values: inUnit(sentAway), key: "k-3" },
        ]}
        max={Math.max(1, sentMost / unit)}
        format={sentFormat}
        tick={sentTick}
        spoken={t("dashboard.network.spoken", { range: spokenRange })}
      />
      <SendingNow />
      <ChartCard
        id="processor"
        wide
        title={t("dashboard.processor.title")}
        summary={
          sampled && cpuAverage != null && boshCpuAverage != null ? (
            <Trans
              t={t}
              i18nKey="dashboard.processor.averaged"
              values={{ bosh: percent(boshCpuAverage), computer: percent(cpuAverage) }}
              components={b}
            />
          ) : (
            t("dashboard.noSamples")
          )
        }
        labels={labels}
        heads={heads}
        by={by}
        area={{ name: t("dashboard.processor.computer"), values: cpuComputer, key: "k-host" }}
        line={{ name: t("dashboard.processor.bosh"), values: cpuBosh, key: "line" }}
        max={100}
        format={percent}
        spoken={t("dashboard.processor.spoken", { range: spokenRange })}
      />
      <FreeSpace disks={disks} error={disksError} />
    </div>
  );
}

/** Kilobits a second as the dashboard says them: "11.8 Mbps", or "12 kbps" under 1 Mbps. */
function mbps(kbps: number): string {
  return kbps < 1000 ? word("common:size.kbps", { n: count(kbps) }) : word("common:size.mbps", { n: mbpsOf(kbps) });
}

/** The rows shown at most; the rest are counted under them. */
const SENDING_SHOWN = 6;

/** Who a line is: its profile, else its address, else the clients past the most counted apart. */
function sendingName(line: Sending): string {
  return line.profile?.name ?? line.address ?? word("activity:dashboard.sending.others");
}

/**
 * What's under a line's name: its device and app, then where it is
 * (places.tsx), with its address beside a profile ("Home network · 192.168.1.40",
 * "United Kingdom · 81.2.69.160"); a line with no sign-in is named by its
 * address, so only its place.
 */
function SendingAbout({ line }: { line: Sending }) {
  const device = line.device ? deviceWords(line.device) : null;
  const app = line.device?.kind === "jellyfin" ? line.device.app : null;
  const about = [device, app].filter(Boolean).join(" · ");
  if (line.address == null) return <>{word("activity:dashboard.sending.othersLine")}</>;
  const home = word("activity:dashboard.sending.home");
  const place: Place | null | undefined =
    line.place ?? (line.home ? { kind: "home" } : line.home === false ? { kind: "none" } : null);
  return (
    <>
      {about && `${about} · `}
      {line.profile ? <PlaceLine place={place} address={line.address} home={home} /> : placeName(place, home)}
    </>
  );
}

/** Who Bosh is sending to now, the busiest first, each with a bar of its share of it all. */
function SendingNow() {
  const { t } = useTranslation("activity");
  const sending = useQuery(sendingQuery);
  const items = sending.data?.items ?? [];
  // Every client, past those listed too: Others is each it holds.
  const clients = sending.data?.clients ?? items.length;
  const all = sending.data?.kbps ?? items.reduce((sum, line) => sum + line.kbps, 0);
  const shown = items.slice(0, SENDING_SHOWN);
  const shownClients = shown.reduce((sum, line) => sum + (line.clients ?? 1), 0);
  return (
    <section className="chart" aria-labelledby="c-sending">
      <h2 id="c-sending">{t("dashboard.sending.title")}</h2>
      {sending.isPending ? (
        <Skeleton className="mt-3 h-24 w-full" />
      ) : sending.error && !sending.data ? (
        <p className="chart-line">{t("dashboard.sending.unread")}</p>
      ) : items.length === 0 ? (
        <p className="chart-line">{t("dashboard.sending.none")}</p>
      ) : (
        <>
          <p className="chart-line">
            {sending.error ? (
              // A later ask failed: the rows are the last ones read, said so.
              <span className="send-stale">
                <Trans
                  t={t}
                  i18nKey="dashboard.sending.stale"
                  values={{ time: timeOf(sending.dataUpdatedAt) }}
                  components={b}
                />
              </span>
            ) : (
              <Trans
                t={t}
                i18nKey="dashboard.sending.line"
                values={{ count: clients, rate: mbps(all) }}
                components={b}
              />
            )}
          </p>
          <ul className="meters send-meters" aria-label={t("dashboard.sending.title")}>
            {shown.map((line) => (
              <li
                key={`${line.profile?.id ?? ""}|${line.address ?? ""}|${line.device ? deviceWords(line.device) : ""}`}
              >
                <span className="m-name" title={sendingName(line)}>
                  {sendingName(line)}
                </span>
                <span className="m-fig">{mbps(line.kbps)}</span>
                <span className="m-sub">
                  <SendingAbout line={line} />
                </span>
                <span className="m-bar" aria-hidden="true">
                  <span style={{ width: `${all > 0 ? Math.max(1, (line.kbps / all) * 100) : 0}%` }} />
                </span>
              </li>
            ))}
          </ul>
          {clients > shownClients && (
            <p className="chart-line send-more">{t("dashboard.sending.more", { count: clients - shownClients })}</p>
          )}
          <PlacesCredit places={shown.map((line) => line.place)} className="mt-3" />
        </>
      )}
    </section>
  );
}

/** Memory's figures to a tenth under 10 GB, else whole. */
function round(value: number): number {
  return value >= 10 ? Math.round(value) : Math.round(value * 10) / 10;
}

/** What a disk holds, as its row names it: "The data folder, Movies". */
function holding(disk: Disk): string {
  const names = disk.holds.map((hold) =>
    hold.what === "library"
      ? (hold.name ?? hold.path)
      : word(
          `activity:dashboard.disks.${hold.what === "data" ? "data" : hold.what === "backups" ? "backups" : "transcoding"}`,
        ),
  );
  return andList([...new Set(names)]);
}

/** A phrase at the start of a row: "The data folder and backups". */
function atStart(phrase: string): string {
  return phrase.charAt(0).toLocaleUpperCase(locale()) + phrase.slice(1);
}

/** A disk under its threshold, said above the charts, so what needs a look isn't at the foot. */
function LowDisks({ disks }: { disks?: Disk[] }) {
  const { t } = useTranslation("activity");
  const low = (disks ?? []).filter((disk) => disk.low);
  if (low.length === 0) return null;
  return (
    <Notice
      tone="trouble"
      icon="alert"
      title={t("dashboard.disks.lowTitle", { count: low.length, names: andList(low.map(holding)) })}
    >
      {t("dashboard.disks.lowLine")}
    </Notice>
  );
}

/** Free space, a row per disk, a disk under its threshold in caution with what Bosh does about it. */
function FreeSpace({ disks, error }: { disks?: Disk[]; error: Error | null }) {
  const { t } = useTranslation("activity");
  return (
    <section className="chart wide" aria-labelledby="c-disks">
      <h2 id="c-disks">{t("dashboard.disks.title")}</h2>
      <p className="chart-line">{t("dashboard.disks.line")}</p>
      {error && !disks && <p className="chart-line">{t("dashboard.disks.none")}</p>}
      {!disks && !error && <Skeleton className="mt-3 h-16 w-full" />}
      {disks && (
        <ul className="meters disk-meters">
          {disks.map((disk) => {
            const used =
              disk.total_bytes > 0 ? Math.min(100, Math.max(0, (1 - disk.free_bytes / disk.total_bytes) * 100)) : 0;
            const what = new Set(disk.holds.map((hold) => hold.what));
            return (
              <li key={disk.holds.map((hold) => hold.path).join("|")} className={disk.low ? "is-low" : undefined}>
                <span className="m-name">{atStart(holding(disk))}</span>
                <span className="m-fig">
                  {t("dashboard.disks.free", { free: size(disk.free_bytes), total: size(disk.total_bytes) })}
                </span>
                <span
                  className="m-bar"
                  role="meter"
                  aria-label={holding(disk)}
                  aria-valuemin={0}
                  aria-valuemax={100}
                  aria-valuenow={Math.round(used)}
                  aria-valuetext={t("dashboard.disks.free", {
                    free: size(disk.free_bytes),
                    total: size(disk.total_bytes),
                  })}
                >
                  <span style={{ width: `${used}%` }} />
                </span>
                {disk.low && (
                  <span className="m-warn">
                    <Icon name="alert" className="size-3.5" />
                    <span>
                      {[
                        t("dashboard.disks.low"),
                        what.has("data") ? t("dashboard.disks.lowData") : null,
                        what.has("transcoding") ? t("dashboard.disks.lowTranscoding") : null,
                        what.has("backups") ? t("dashboard.disks.lowBackups") : null,
                        what.has("library") ? t("dashboard.disks.lowLibrary") : null,
                      ]
                        .filter(Boolean)
                        .join(" ")}
                    </span>
                  </span>
                )}
              </li>
            );
          })}
        </ul>
      )}
    </section>
  );
}

/** What the dashboard has later, said as to come: notes under a small heading, not cards. */
function Later() {
  const { t } = useTranslation("activity");
  return (
    <section className="dash-later" aria-labelledby="c-later">
      <h2 id="c-later">{t("dashboard.later.title")}</h2>
      <div className="later-pair">
        {(["liveTv", "paired"] as const).map((note) => (
          <LaterBox key={note} width="max-w-none">
            <Trans
              t={t}
              i18nKey={`dashboard.later.${note}`}
              components={{ b: <strong className="font-semibold text-ink-soft" /> }}
            />
          </LaterBox>
        ))}
      </div>
    </section>
  );
}
