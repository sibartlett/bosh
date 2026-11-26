// A library's scan as it runs (specs/scanning.md#progress,
// DESIGN.md#progress-and-status-bars): asked for again every few seconds
// while the event stream says it runs. Home says a first scan above its
// rows (specs/web.md#home): the files ready and the time left once the
// pace is known, with Details to its stages in Settings for
// administrators; the works it finds arrive in their rows as it goes.
import { useQueries, useQuery } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call, type Library, type Me } from "./api";
import { count, scanLeft } from "./format";
import { t } from "./i18n";
import { isAdmin, librariesQuery, useScanning, useScans } from "./shell";
import { Button, buttonClass, Icon } from "./ui";

/** How often a scan running is asked for again. */
export const scanEvery = 2000;

/**
 * How often a scan queued with none running is asked for again, `since`
 * it was asked for (milliseconds since 1970): soon at first, as a scan's
 * end comes a moment before its job's; then less often, to every half
 * minute, as it may be waiting behind other work.
 */
export function waitingEvery(since: number): number {
  return Math.min(30_000, Math.max(scanEvery, (Date.now() - since) / 10));
}

export function scanQuery(library: string) {
  return {
    queryKey: ["scan", library],
    queryFn: () => call(api.GET("/api/v1/libraries/{id}/scan", { params: { path: { id: library } } })),
  };
}

/** `library`'s scan, asked for again while one of its scans runs. */
export function useScanStatus(library: string) {
  const { running } = useScans(library);
  return useQuery({ ...scanQuery(library), refetchInterval: running > 0 ? scanEvery : false });
}

/** "4,810 of 6,152 files ready", or so far while it's still finding them. */
export function filesReady(status: { listed: boolean; found: number; grouped: number }): string {
  return status.listed
    ? t("shell:scan.filesReadyOf", { count: status.found, ready: count(status.grouped), total: count(status.found) })
    : t("shell:scan.filesReadySoFar", { count: status.grouped, ready: count(status.grouped) });
}

/**
 * Whether a work a page shows has arrived since it first loaded, while a
 * library it shows is being filled: the works there at first aren't.
 */
export function useArrivals(ids: readonly string[] | undefined, filling: boolean): (id: string) => boolean {
  const [first, setFirst] = useState<ReadonlySet<string> | null>(null);
  if (first === null && ids) setFirst(new Set(ids));
  return (id) => filling && first !== null && !first.has(id);
}

/**
 * Home's status for the libraries filling: each one's first scan while it
 * runs, then that it's finished, until it's dismissed.
 */
export function HomeScanStatus({ me }: { me: Me }) {
  const scanning = useScanning();
  const libraries = useQuery(librariesQuery);
  // The libraries whose first scan this page has shown, so its end is said.
  const [shown, setShown] = useState<ReadonlySet<string>>(() => new Set());
  const [dismissed, setDismissed] = useState<ReadonlySet<string>>(() => new Set());
  const candidates = [...new Set([...scanning, ...shown])].filter((id) => !dismissed.has(id));
  const statuses = useQueries({
    queries: candidates.map((id) => ({
      ...scanQuery(id),
      // Once a scan has listed its files and says it isn't a first, Home
      // has nothing to say of it: it isn't asked again until the next
      // starts. (A first says so once its listing has found the folder.)
      refetchInterval: (query: { state: { data?: { first: boolean; scanning: boolean; listed: boolean } } }) => {
        const data = query.state.data;
        return scanning.has(id) && !(data?.scanning && data.listed && !data.first) ? scanEvery : false;
      },
    })),
  });
  const filling = candidates.flatMap((id, n) => {
    const status = statuses[n]?.data;
    const library = libraries.data?.items.find((l) => l.id === id);
    if (!status || !library) return [];
    const running = scanning.has(id) && status.scanning;
    if (running && !status.first) return [];
    if (!running && !shown.has(id)) return [];
    return [{ library, status, running }];
  });
  const fresh = filling.filter((f) => f.running && !shown.has(f.library.id));
  if (fresh.length > 0) setShown((was) => new Set([...was, ...fresh.map((f) => f.library.id)]));
  if (filling.length === 0) return null;
  return (
    <>
      {filling.map(({ library, status, running }) => (
        <FirstScan
          key={library.id}
          library={library}
          status={status}
          running={running}
          admin={isAdmin(me)}
          onDismiss={() => setDismissed((was) => new Set(was).add(library.id))}
        />
      ))}
    </>
  );
}

type Status = NonNullable<ReturnType<typeof useScanStatus>["data"]>;

function FirstScan(props: { library: Library; status: Status; running: boolean; admin: boolean; onDismiss: () => void }) {
  const { library, status, running } = props;
  const id = `scan-${library.id}`;
  const { t } = useTranslation("shell");
  const ready = status.listed && status.found > 0 ? status.grouped / status.found : 0;
  return (
    <section
      aria-labelledby={id}
      className={`scan-status @container mb-section flex flex-col gap-5 rounded-lg px-4 pt-5 pb-6 ${running ? "bg-sunken" : "bg-tint-soft pb-5"}`}
    >
      <div className="flex items-start gap-4 @max-[34rem]:grid @max-[34rem]:grid-cols-[2.5rem_minmax(0,1fr)] @max-[34rem]:gap-3">
        <span
          className={`grid size-10 place-items-center rounded-md ${running ? "bg-tint-soft text-primary-soft" : "bg-primary text-on-night"}`}
        >
          <Icon name={running ? "refresh" : "check"} className={running ? "scan-turning size-5" : "size-5"} />
        </span>
        <div className="min-w-0 flex-1">
          <h2 id={id} className="font-display text-subheading">
            {running ? (
              t("scan.firstScanOf", { library: library.name })
            ) : (
              // Several may finish: screen readers hear which.
              <>
                <span aria-hidden="true">{t("scan.finished")}</span>
                <span className="sr-only">{t("scan.finishedOf", { library: library.name })}</span>
              </>
            )}
          </h2>
          <p className="mt-1 flex flex-wrap gap-x-2 text-sm text-ink-soft">
            {running ? (
              <>
                <span>{status.seconds_left == null ? t("scan.workingOut") : scanLeft(status.seconds_left)}</span>
                <span aria-hidden="true" className="text-faint @max-[34rem]:hidden">
                  ·
                </span>
                <span>{t("scan.playable")}</span>
              </>
            ) : (
              <span>
                {t("scan.ready", { count: status.files, files: count(status.files), library: library.name })}
              </span>
            )}
          </p>
        </div>
        {running
          ? props.admin && (
              <Link
                className={buttonClass("secondary", "self-center @max-[34rem]:col-start-2 @max-[34rem]:justify-self-start")}
                to="/settings/libraries"
                aria-label={t("scan.detailsOf", { library: library.name })}
              >
                {t("scan.details")}
              </Link>
            )
          : (
              <Button
                kind="secondary"
                className="self-center @max-[34rem]:col-start-2 @max-[34rem]:justify-self-start"
                onClick={props.onDismiss}
              >
                {t("scan.dismiss")}
              </Button>
            )}
      </div>
      {running && (
        <p className="grid grid-cols-[minmax(0,1fr)_auto] items-center gap-4">
          <progress
            className="scan-bar"
            max={1}
            value={ready}
            aria-label={t("scan.progress", { library: library.name })}
          />
          <span className="text-sm font-medium text-ink-soft tabular-nums">{filesReady(status)}</span>
        </p>
      )}
    </section>
  );
}
