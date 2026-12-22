// The end of setup (DESIGN.md#the-shell, "The end of setup";
// mockups/web/signin.html, screens.ready): a moment to arrive, saying the
// server is ready and what happens now, then Home when the owner chooses.
// With no library yet, Add a library leads and Go to Home follows.
import { useQueries, useQuery } from "@tanstack/react-query";
import { useEffect, useRef } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import iconUrl from "../brand/icon.svg";
import { count, scanLeft } from "../format";
import { filesReady, scanEvery, scanQuery } from "../scanStatus";
import { scanKinds } from "../scanKinds";
import { librariesQuery } from "../shell";
import { Door, Lede, Panel, Title } from "../signin/Door";
import { serverQuery } from "../signin/session";
import { signInQuery } from "../movingIn/data";
import { announce, buttonClass, Problem, Skeleton, WindowTitle } from "../ui";
import { plexPath, setupProgressQuery } from "./progress";

export function Ready() {
  const { t } = useTranslation("setup");
  const server = useQuery(serverQuery);
  const libraries = useQuery(librariesQuery);
  const name = server.data?.name || "Bosh";
  const items = libraries.data?.items ?? [];
  const kinds = scanKinds(libraries.data);
  const scannable = items.filter((library) => kinds.includes(library.kind));
  const button = "min-h-12 rounded-full px-6 text-base max-wide:w-full";
  // Bringing a Plex server over: choosing what comes over leads.
  const plex = plexPath(useQuery(setupProgressQuery).data ?? null);
  const sign = useQuery({ ...signInQuery, enabled: plex });
  const plexServer = plex && sign.data?.signed_in ? sign.data.server : null;
  if (plexServer) {
    return (
      <Door appearance arrival>
        <WindowTitle title={t("ready.pageTitle", { name })} />
        <Panel className="mx-auto max-w-[36rem] text-center">
          <img
            className="door-stamp mx-auto mb-7 block size-22 rounded-[20px] shadow-md"
            src={iconUrl}
            width={88}
            height={88}
            alt=""
          />
          <Title className="text-title">{t("ready.title", { name })}</Title>
          <Lede className="mx-auto max-w-[34rem]">{t("ready.plex", { name: plexServer.name })}</Lede>
          <div className="mt-8 flex flex-wrap justify-center gap-4 max-wide:gap-2">
            <Link to="/settings/moving-in/plan/libraries" className={buttonClass("primary", button)}>
              {t("ready.choose")}
            </Link>
            <Link to="/" className={buttonClass("secondary", button)}>
              {t("ready.goHome")}
            </Link>
          </div>
        </Panel>
      </Door>
    );
  }
  return (
    <Door appearance arrival>
      <WindowTitle title={t("ready.pageTitle", { name })} />
      <Panel className="mx-auto max-w-[36rem] text-center">
        <img
          className="door-stamp mx-auto mb-7 block size-22 rounded-[20px] shadow-md"
          src={iconUrl}
          width={88}
          height={88}
          alt=""
        />
        <Title className="text-title">{t("ready.title", { name })}</Title>
        {libraries.isPending ? (
          <Skeleton className="mx-auto mt-3 h-14 w-full max-w-[34rem]" />
        ) : libraries.error && !libraries.data ? (
          <Problem error={libraries.error} retry={() => void libraries.refetch()} />
        ) : scannable.length > 0 ? (
          <>
            <FirstScan libraries={scannable} />
            <div className="mt-8 flex flex-wrap justify-center gap-4 max-wide:gap-2">
              <Link to="/" className={buttonClass("primary", button)}>
                {t("ready.goHome")}
              </Link>
            </div>
          </>
        ) : items.length > 0 ? (
          <>
            <Lede className="mx-auto max-w-[34rem]">{t("ready.notYet")}</Lede>
            <div className="mt-8 flex flex-wrap justify-center gap-4 max-wide:gap-2">
              <Link to="/settings/libraries/new" className={buttonClass("primary", button)}>
                {t("ready.add")}
              </Link>
              <Link to="/" className={buttonClass("secondary", button)}>
                {t("ready.goHome")}
              </Link>
            </div>
          </>
        ) : (
          <>
            <Lede className="mx-auto max-w-[34rem]">{t("ready.none")}</Lede>
            <div className="mt-8 flex flex-wrap justify-center gap-4 max-wide:gap-2">
              <Link to="/settings/libraries/new" className={buttonClass("primary", button)}>
                {t("ready.add")}
              </Link>
              <Link to="/" className={buttonClass("secondary", button)}>
                {t("ready.goHome")}
              </Link>
            </div>
          </>
        )}
      </Panel>
    </Door>
  );
}

/** Setup has no event stream. Follow each library until its first scan ends. */
function FirstScan({ libraries }: { libraries: { id: string; name: string }[] }) {
  const { t } = useTranslation(["setup", "shell"]);
  const statuses = useQueries({
    queries: libraries.map(({ id }) => ({
      ...scanQuery(id),
      staleTime: 0,
      refetchInterval: (query: { state: { data?: { scanning: boolean; queued?: boolean | null } } }) =>
        query.state.data?.scanning || query.state.data?.queued ? scanEvery : false,
    })),
  });
  const index = statuses.findIndex(({ data, error }) => !error && data?.scanning && data.first);
  const scan = statuses[index]?.data;
  const library = libraries[index];
  const failed = statuses.find(({ error }) => error);
  const finished = !failed && statuses.every(({ data }) => data && !data.scanning && !data.queued);
  const last = useRef({ id: "", quarter: 0, timed: false });
  useEffect(() => {
    if (finished && last.current.id) {
      announce(t("ready.home"));
      last.current = { id: "", quarter: 0, timed: false };
    }
    if (!library || !scan) return;
    const quarter = scan.listed && scan.found ? Math.floor((4 * scan.grouped) / scan.found) : 0;
    const was = last.current;
    const timed = scan.seconds_left != null;
    if (was.id === library.id && quarter <= was.quarter && (!timed || was.timed)) return;
    last.current = { id: library.id, quarter, timed: timed || (was.id === library.id && was.timed) };
    announce(
      [t("shell:scan.firstScanOf", { library: library.name }), filesReady(scan), timed && scanLeft(scan.seconds_left)]
        .filter(Boolean)
        .join(". "),
    );
  }, [finished, library, scan, t]);
  if (!scan && failed?.error) return <Problem error={failed.error} retry={() => void failed.refetch()} />;
  return (
    <Lede className="mx-auto max-w-[34rem]">
      {scan && library ? (
        <>
          {t("shell:scan.firstScanOf", { library: library.name })}
          <span className="mt-2 block tabular-nums">
            {filesReady(scan)}
            {scan.seconds_left != null && ` · ${scanLeft(scan.seconds_left)}`}
          </span>
          {t("shell:scan.playable")}
        </>
      ) : finished ? (
        t("ready.home")
      ) : (
        t("ready.reading", { count: libraries.length, shown: count(libraries.length) })
      )}
    </Lede>
  );
}
