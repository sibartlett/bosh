// A title outside the library. Once requested, its page follows the work.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { useTranslation } from "react-i18next";
import { Navigate, useLocation, useParams } from "react-router";
import { api, call, Failure } from "../api";
import { longDate } from "../format";
import { NothingHere } from "../nothingHere";
import { SearchBack } from "../SearchBack";
import { announce, BareButton, Icon, PHONE, Problem, Skeleton, useMediaQuery, usePageTitle } from "../ui";
import { Sheet, WorkHero } from "../workHero";
import { notHereQuery, REQUESTS, type NotHerePage as Page, type RequestView } from "./data";
import { Asks, RequestButton } from "./Request";
import { NotHerePoster } from "./NotHere";

/** `/not-here/:kind/:tmdb`: a title that isn't here, for a profile shown them; else Nothing here. */
export function NotHerePage() {
  const { kind = "", tmdb = "" } = useParams();
  const title = useQuery({ ...notHereQuery(kind, tmdb), retry: false });
  usePageTitle(title.data?.title);
  const error = title.error;
  // Here after all: its work's page.
  if (error instanceof Failure && error.status === 409 && typeof error.details.work === "string")
    return <Navigate to={`/works/${error.details.work}`} replace />;
  if ((error instanceof Failure && error.status === 404) || !["movie", "show"].includes(kind)) return <NothingHere />;
  if (error && !title.data) return <Problem error={error} retry={() => void title.refetch()} />;
  if (!title.data) {
    return (
      <div className="title" aria-busy="true">
        <Skeleton className="film-banner" />
      </div>
    );
  }
  return <Loaded key={`${kind}/${tmdb}`} page={title.data} />;
}

function Loaded({ page }: { page: Page }) {
  const { t } = useTranslation("requests");
  const wide = !useMediaQuery(PHONE);
  const client = useQueryClient();
  const searchFrom = (useLocation().state as { searchFrom?: string } | null)?.searchFrom;
  const [made, setMade] = useState<RequestView | null>(null);
  const [listed, setListed] = useState(page.my_list);
  const list = useMutation({
    mutationFn: (to: boolean) =>
      call(
        api.PUT("/api/v1/not-here/{kind}/{tmdb}/my-list", {
          params: { path: { kind: page.kind, tmdb: page.tmdb } },
          body: { listed: to },
        }),
      ),
    onSuccess: (answer) => {
      setListed(answer.listed);
      announce(answer.listed ? t("list.added", { title: page.title }) : t("list.removed", { title: page.title }));
      void client.invalidateQueries({ queryKey: ["my-list"] });
      void client.invalidateQueries({ queryKey: ["home"] });
      void client.invalidateQueries({ queryKey: [REQUESTS, "not-here"] });
    },
  });
  // Requested, its work is here: its page follows it, from its library.
  if (made) return <Navigate to={`/works/${made.work}`} replace state={searchFrom ? { searchFrom } : null} />;
  const comes = page.date && Date.parse(page.date) > Date.now() ? t("state.out", { date: longDate(page.date) }) : null;
  const facts = [
    page.year != null ? String(page.year) : null,
    page.kind === "show"
      ? page.seasons?.length
        ? t("page.seasons", { count: page.seasons.length })
        : t("page.show")
      : t("page.film"),
    comes,
  ].filter((x): x is string => !!x);
  const actions = (
    <div className="sheet-actions rq-actions" data-start-row="">
      <RequestButton
        subject={{ tmdb: page.tmdb, kind: page.kind, title: page.title }}
        size="page"
        pageStart
        show={page.kind === "show" ? { seasons: page.seasons ?? [] } : undefined}
        onRequested={setMade}
      />
      <Asks error={list.error?.message}>
        <BareButton
          className="sheet-secondary"
          aria-pressed={listed}
          disabled={list.isPending}
          onClick={() => list.mutate(!listed)}
        >
          <Icon name={listed ? "check" : "plus"} />
          {listed ? t("list.inMyList") : t("list.myList")}
        </BareButton>
      </Asks>
    </div>
  );
  const poster = page.poster
    ? { address: page.poster.address, hash: page.poster.hash ?? "", width: null, height: null }
    : null;
  return (
    <article className="title rq-page">
      <WorkHero
        work={{
          title: page.title,
          backdrop: null,
          poster,
          logo: null,
          logo_tone: null,
          library: null,
          summary: page.overview,
        }}
        wide={wide}
        back={<SearchBack art>{<BackLink />}</SearchBack>}
        facts={
          <p className="sheet-facts">
            {facts.map((fact) => (
              <span key={fact}>{fact}</span>
            ))}
            <span className="rq-not-here">{t("notHere")}</span>
          </p>
        }
        actions={actions}
        aside={
          <div className="rq-poster">
            <NotHerePoster card={page} />
          </div>
        }
      />
      <Sheet notice={null} story={wide ? null : page.overview} />
    </article>
  );
}

/** Back, to wherever the title was met. */
function BackLink() {
  const { t } = useTranslation("requests");
  return (
    <button type="button" className="back on-art" onClick={() => history.back()}>
      <Icon name="left" />
      {t("page.back")}
    </button>
  );
}
