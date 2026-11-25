// Works in a list, as the thin client shows them until the browsing pages
// (specs/web.md#libraries) come: a poster, the title and year, and Play.
import { Link } from "react-router";
import type { WorkSummary } from "./api";
import { Badge, buttonClass } from "./ui";

/** How wide a poster is shown in a list. */
const posterWidth = 92;

/** A poster's height at {@link posterWidth}, as tall as its picture is for its width; 2:3 when its size isn't known. */
function posterHeight(poster: { width?: number | null; height?: number | null }): number {
  if (!poster.width || !poster.height) return Math.round(posterWidth * 1.5);
  return Math.round((posterWidth * poster.height) / poster.width);
}

export function WorkList({ works }: { works: WorkSummary[] }) {
  return (
    <ul className="flex flex-col divide-y divide-line">
      {works.map((work) => (
        <WorkItem key={work.id} work={work} />
      ))}
    </ul>
  );
}

/** A work in a list: its poster, its title and year, and a link to play it. */
function WorkItem({ work }: { work: WorkSummary }) {
  const title = work.year == null ? work.title : `${work.title} (${work.year})`;
  return (
    <li className="flex items-center gap-4 py-3">
      {work.poster ? (
        // The title beside it says what it is.
        <img
          className="h-auto shrink-0 rounded-sm bg-forest"
          src={work.poster.address}
          alt=""
          loading="lazy"
          width={posterWidth}
          height={posterHeight(work.poster)}
        />
      ) : (
        <span className="block aspect-[2/3] w-[92px] shrink-0 rounded-sm bg-forest" />
      )}
      <span className="flex-1 text-md">{title}</span>
      {work.available ? (
        <Link to={`/play/${work.id}`} state={{ title }} aria-label={`Play ${title}`} className={buttonClass("primary")}>
          Play
        </Link>
      ) : (
        <Badge>Unavailable</Badge>
      )}
    </li>
  );
}
