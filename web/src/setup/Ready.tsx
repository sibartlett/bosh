// The end of setup (DESIGN.md#the-shell, "The end of setup";
// mockups/web/signin.html, screens.ready): a moment to arrive, saying the
// server is ready and what happens now, then Home when the owner chooses.
// With no library yet, Add a library leads and Go to Home follows.
import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import iconUrl from "../brand/icon.svg";
import { count } from "../format";
import { t } from "../i18n";
import { scanned } from "../settings/LibrariesArea";
import { librariesQuery } from "../shell";
import { Door, Lede, Panel, Title } from "../signin/Door";
import { serverQuery } from "../signin/session";
import { signInQuery } from "../movingIn/data";
import { buttonClass, Skeleton } from "../ui";
import { plexPath, setupProgressQuery } from "./progress";

/** What's read now: movie libraries, for this version; the others later. */
function reading(found: number, others: number): string {
  const shown = { count: found, shown: count(found) };
  return others > 0
    ? t("setup:ready.readingLater", {
        reading: t("setup:ready.readingMovies", shown),
        later: t("setup:ready.later", { count: others }),
      })
    : t("setup:ready.reading", { reading: t("setup:ready.readingAll", shown) });
}

export function Ready() {
  const { t } = useTranslation("setup");
  const server = useQuery(serverQuery);
  const libraries = useQuery(librariesQuery);
  const name = server.data?.name || "Bosh";
  const items = libraries.data?.items ?? [];
  // Only what's read now: movie libraries, for this version.
  const found = items.filter((library) => scanned(library.kind)).length;
  const button = "min-h-12 rounded-full px-6 text-base max-wide:w-full";
  // Bringing a Plex server over: choosing what comes over leads.
  const plex = plexPath(useQuery(setupProgressQuery).data ?? null);
  const sign = useQuery({ ...signInQuery, enabled: plex });
  const plexServer = plex && sign.data?.signed_in ? sign.data.server : null;
  if (plexServer) {
    return (
      <Door appearance arrival>
        <title>{t("ready.pageTitle", { name })}</title>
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
      <title>{t("ready.pageTitle", { name })}</title>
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
        ) : found > 0 ? (
          <>
            <Lede className="mx-auto max-w-[34rem]">{reading(found, items.length - found)}</Lede>
            <div className="mt-8 flex flex-wrap justify-center gap-4 max-wide:gap-2">
              <Link to="/" className={buttonClass("primary", button)}>
                {t("ready.goHome")}
              </Link>
            </div>
          </>
        ) : items.length > 0 ? (
          <>
            <Lede className="mx-auto max-w-[34rem]">{t("ready.notYet", { count: items.length })}</Lede>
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
