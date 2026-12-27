import type { WorkSummary } from "./api";
import { PosterCard, POSTER_ROW } from "./browse";
import { VirtualList } from "./ui/VirtualList";

/** A grid of posters, as a library browses (DESIGN.md#shelf-and-grid): drawn only near the window. */
export function PosterGrid(props: {
  works: WorkSummary[];
  place: string;
  keep?: string;
  positions?: ReadonlyMap<string, number>;
  /** Another order or search of it is loading: it's dimmed. */
  waiting?: boolean;
}) {
  const { works, place, keep, waiting } = props;
  return (
    <VirtualList
      className="poster-grid"
      role="list"
      aria-busy={waiting || undefined}
      items={works}
      reuseCells
      keep={keep}
      positions={props.positions}
      itemKey={(work) => work.id}
      estimate={POSTER_ROW}
      place={place}
    >
      {(work) => (
        <li>
          <PosterCard work={work} />
        </li>
      )}
    </VirtualList>
  );
}
