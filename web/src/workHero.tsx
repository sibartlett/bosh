// The hero and story shared by films, shows and titles outside the library.
import { useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import type { WorkDetail } from "./api";
import { Picture } from "./browse";
import { libraryHome } from "./libraryHome";
import { wideWidths } from "./pictures";
import { SearchBack } from "./SearchBack";
import { drawnLogo, TitleBox } from "./titleLogo";
import { Icon, useClamped } from "./ui";

/**
 * What comes between the hero and the details, when there's any: a work
 * waiting for its match says so, and on a phone the story follows the
 * actions.
 */
export function Sheet({ notice, story }: { notice: ReactNode; story: string | null | undefined }) {
  const { t } = useTranslation("work");
  if (!notice && !story) return null;
  return (
    <div className="film-sheet">
      {notice}
      {story && (
        <section className="sheet-story" aria-label={t("synopsis")}>
          <p className="story" dir="auto">
            {story}
          </p>
        </section>
      )}
    </div>
  );
}

type Lead = Pick<WorkDetail, "title" | "backdrop" | "poster" | "logo" | "logo_tone" | "library">;

/** A work's logo's laid-out width on its page (DESIGN.md#title-logos). */
const leadLogoSizes = "(max-width: 680px) 72vw, 420px";

/**
 * The hero a work's page leads with (DESIGN.md#title-logos): its backdrop
 * with night over its left (on a phone, on top fading into a night band),
 * or without one its poster blurred, and on that night its logo or title
 * and `facts`; on a wide screen the story, three lines with More. Then
 * `actions`, always here (on a phone drawn on the page under the night),
 * so a dialog they opened lives through a turn of the phone. No poster.
 */
export function WorkHero({
  work,
  wide,
  facts,
  actions,
  back,
  aside,
}: {
  work: Lead & { summary?: string | null };
  wide: boolean;
  facts: ReactNode;
  actions: ReactNode;
  /** In place of the way back to its library (a title that isn't here has none). */
  back?: ReactNode;
  /** Beside the copy: a title that isn't here's own poster. */
  aside?: ReactNode;
}) {
  const [failed, setFailed] = useState<string>();
  const art = work.backdrop && work.backdrop.address !== failed ? work.backdrop : null;
  const poster = work.poster;
  return (
    <div className={art ? "film-banner lead has-art" : poster ? "film-banner lead" : "film-banner lead plain"}>
      <div className="lead-frame">
        {art ? (
          <Picture
            key={art.address}
            className="lead-art"
            src={art.address}
            width={art.width}
            height={art.height}
            widths={wideWidths}
            sizes="100vw"
            eager
            onError={() => setFailed(art.address)}
          />
        ) : poster ? (
          // Blurred away, so its smallest copy does.
          <img
            className="lead-blur"
            src={`${poster.address}${poster.address.includes("?") ? "&" : "?"}width=240`}
            alt=""
          />
        ) : null}
      </div>
      {back ?? <SearchBack art>{work.library && <BackLink library={work.library} />}</SearchBack>}
      <div className={wide ? "lead-copy dark-island" : "lead-copy"}>
        <div className={wide ? "sheet-info" : "sheet-info dark-island"}>
          <TitleBox as="h1" title={work.title} logo={drawnLogo(work)} sizes={leadLogoSizes} />
          {facts}
        </div>
        {wide && work.summary && <LeadStory summary={work.summary} />}
        {actions}
      </div>
      {aside}
    </div>
  );
}

/** The story in the hero: three lines, and More when the clamp hides some. */
function LeadStory({ summary }: { summary: string }) {
  const { t } = useTranslation("work");
  const [open, setOpen] = useState(false);
  const story = useRef<HTMLParagraphElement>(null);
  const clamped = useClamped(story, open, summary);
  const id = useId();
  return (
    <div className={open ? "lead-story open" : "lead-story"}>
      <p ref={story} id={id} className="story" dir="auto">
        {summary}
      </p>
      {(clamped || open) && (
        <button
          type="button"
          className="link-button lead-more"
          aria-controls={id}
          aria-expanded={open}
          // Named apart from the actions' More.
          aria-label={open ? t("story.less") : t("story.more")}
          onClick={() => setOpen(!open)}
        >
          {open ? t("story.lessShort") : t("story.moreShort")}
        </button>
      )}
    </div>
  );
}

function BackLink({ library }: { library: NonNullable<WorkDetail["library"]> }) {
  return (
    <Link className="back on-art" to={libraryHome(library)}>
      <Icon name="left" />
      {library.name}
    </Link>
  );
}
