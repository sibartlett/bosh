// The end of setup (DESIGN.md#the-shell, "The end of setup";
// mockups/web/signin.html, screens.ready): a moment to arrive, saying the
// server is ready and what happens now, then Home when the owner chooses.
// With no library yet, Add a library leads and Go to Home follows.
import { useQuery } from "@tanstack/react-query";
import { Link } from "react-router";
import iconUrl from "../brand/icon.svg";
import { scanned } from "../settings/LibrariesArea";
import { librariesQuery } from "../shell";
import { Door, Lede, Panel, Title } from "../signin/Door";
import { serverQuery } from "../signin/session";
import { buttonClass, Skeleton } from "../ui";

/** What's read now: movie libraries, for this version; the others later. */
function reading(found: number, others: number): string {
  const what = others > 0 ? "movie " : "";
  const libraries = found === 1 ? `your ${what}library` : `your ${found} ${what}libraries`;
  const later = others > 0 ? ` ${others === 1 ? "Your other library fills" : "Your other libraries fill"} in a later version.` : "";
  return `It's reading ${libraries} now. Films arrive on Home as they're found, and each plays as soon as it's there.${later}`;
}

export function Ready() {
  const server = useQuery(serverQuery);
  const libraries = useQuery(librariesQuery);
  const name = server.data?.name || "Bosh";
  const items = libraries.data?.items ?? [];
  // Only what's read now: movie libraries, for this version.
  const found = items.filter((library) => scanned(library.kind)).length;
  const button = "min-h-12 rounded-full px-6 text-base max-wide:w-full";
  return (
    <Door appearance arrival>
      <title>{`Ready · ${name}`}</title>
      <Panel className="mx-auto max-w-[36rem] text-center">
        <img className="door-stamp mx-auto mb-7 block size-22 rounded-[20px] shadow-md" src={iconUrl} width={88} height={88} alt="" />
        <Title className="text-title">{`${name} is ready`}</Title>
        {libraries.isPending ? (
          <Skeleton className="mx-auto mt-3 h-14 w-full max-w-[34rem]" />
        ) : found > 0 ? (
          <>
            <Lede className="mx-auto max-w-[34rem]">
              {reading(found, items.length - found)}
            </Lede>
            <div className="mt-8 flex flex-wrap justify-center gap-4 max-wide:gap-2">
              <Link to="/" className={buttonClass("primary", button)}>
                Go to Home
              </Link>
            </div>
          </>
        ) : items.length > 0 ? (
          <>
            <Lede className="mx-auto max-w-[34rem]">
              Bosh reads movie libraries for now, so {items.length === 1 ? "yours fills" : "yours fill"} in a later version.
              Add a movie library, and Home fills as Bosh reads it.
            </Lede>
            <div className="mt-8 flex flex-wrap justify-center gap-4 max-wide:gap-2">
              <Link to="/settings/libraries/new" className={buttonClass("primary", button)}>
                Add a library
              </Link>
              <Link to="/" className={buttonClass("secondary", button)}>
                Go to Home
              </Link>
            </div>
          </>
        ) : (
          <>
            <Lede className="mx-auto max-w-[34rem]">Add a library, a folder of films or shows, and Home fills as Bosh reads it.</Lede>
            <div className="mt-8 flex flex-wrap justify-center gap-4 max-wide:gap-2">
              <Link to="/settings/libraries/new" className={buttonClass("primary", button)}>
                Add a library
              </Link>
              <Link to="/" className={buttonClass("secondary", button)}>
                Go to Home
              </Link>
            </div>
          </>
        )}
      </Panel>
    </Door>
  );
}
