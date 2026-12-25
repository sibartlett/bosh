// A library's Filters (specs/web.md#libraries, DESIGN.md#a-shows-seasons-and-episodes,
// mockups/web/index.html's browseShows): Watch status, Genre and
// Availability, behind one button beside the count, the chosen ones kept
// in the address and shown as chips that each take theirs off. The
// server filters (`watch`, `genre`, `available`); the genres to choose
// from are the library's (`GET /libraries/{id}/genres`).
import { useQuery } from "@tanstack/react-query";
import { useId, useRef, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { api, call } from "./api";
import { Field, Icon, IconButton } from "./ui";
import { sortsFor, startsDescending, type Sort } from "./workSorts";

/** The order in the address, among those a library has: `shows`, one of shows. */
export function useOrder(shows: boolean) {
  const [params, setParams] = useSearchParams();
  const sort = sortsFor(shows).find((value) => value === params.get("sort")) ?? "title";
  const descending = params.get("descending") === "1";
  function change(value: Sort, reverse: boolean) {
    const next = new URLSearchParams(params);
    if (value === "title") next.delete("sort");
    else next.set("sort", value);
    if (reverse) next.set("descending", "1");
    else next.delete("descending");
    setParams(next, { replace: true });
  }
  return { sort, descending, change };
}

function LibrarySort({ shows }: { shows: boolean }) {
  const { t } = useTranslation("library");
  const { sort, descending, change } = useOrder(shows);
  const sorts = sortsFor(shows);
  return (
    <div className="library-sort">
      <Field label={t("sort")} className="library-sort-field">
        {({ id }) => (
          <select
            id={id}
            value={sort}
            onChange={(event) => {
              const next = sorts.find((value) => value === event.target.value);
              if (next) change(next, startsDescending(next));
            }}
          >
            {sorts.map((value) => (
              <option key={value} value={value}>
                {t(`sorts.${value}`)}
              </option>
            ))}
          </select>
        )}
      </Field>
      {sort !== "random" && (
        <IconButton
          icon={descending ? "down" : "up"}
          label={t("reverse")}
          aria-description={t(descending ? "descending" : "ascending")}
          onClick={() => change(sort, !descending)}
        />
      )}
    </div>
  );
}

/** The filters chosen, as the address and the server name them. */
export interface Filters {
  watch?: "not_started" | "started" | "watched";
  genre?: string;
  available?: true;
}

const WATCH = ["not_started", "started", "watched"] as const;

/** The filters in the address; what isn't one is left out. */
export function useFilters(): [Filters, (next: Filters) => void] {
  const [params, setParams] = useSearchParams();
  const watch = WATCH.find((w) => w === params.get("watch"));
  const genre = params.get("genre") || undefined;
  const filters: Filters = {
    ...(watch ? { watch } : {}),
    ...(genre ? { genre } : {}),
    ...(params.get("available") === "1" ? { available: true } : {}),
  };
  const set = (next: Filters) => {
    const kept = new URLSearchParams(params);
    for (const key of ["watch", "genre", "available"]) kept.delete(key);
    if (next.watch) kept.set("watch", next.watch);
    if (next.genre) kept.set("genre", next.genre);
    if (next.available) kept.set("available", "1");
    setParams(kept, { replace: true });
  };
  return [filters, set];
}

/** Whether any filter is chosen. */
export function filtering(filters: Filters): boolean {
  return Object.keys(filters).length > 0;
}

/** The button and its panel, and the chosen filters as chips. */
export function LibraryFilters({
  library,
  shows,
  filters,
  onChange,
  count,
  end,
}: {
  library: string;
  /** Whether it's a library of shows, which has a sort of its own. */
  shows: boolean;
  filters: Filters;
  onChange: (next: Filters) => void;
  count: string;
  /** What goes at the bar's end, as New collection does on Collections' (Scan now). */
  end?: ReactNode;
}) {
  const { t } = useTranslation("library");
  const [open, setOpen] = useState(false);
  const panel = useId();
  const toggle = useRef<HTMLButtonElement>(null);
  const genres = useQuery({
    queryKey: ["genres", library],
    queryFn: () => call(api.GET("/api/v1/libraries/{id}/genres", { params: { path: { id: library } } })),
    enabled: open || !!filters.genre,
    staleTime: 60_000,
  });
  const chosen = (
    [
      ["watch", filters.watch ? t(`filters.watchOptions.${filters.watch}`) : null, t("filters.watch")],
      ["genre", filters.genre ?? null, t("filters.genre")],
      ["available", filters.available ? t("filters.availableOnly") : null, t("filters.available")],
    ] as const
  ).filter(([, value]) => value !== null);
  const without = (key: keyof Filters) => {
    const { [key]: _, ...rest } = filters;
    onChange(rest);
    toggle.current?.focus();
  };
  return (
    <>
      <div className="tools filter-tools" data-nav-toolbar="">
        <LibrarySort shows={shows} />
        <button
          ref={toggle}
          type="button"
          className="filter-toggle"
          aria-expanded={open}
          aria-controls={panel}
          onClick={() => setOpen(!open)}
        >
          <Icon name="sliders" />
          {chosen.length > 0 ? t("filters.titleCount", { count: chosen.length }) : t("filters.title")}
        </button>
        <span role="status">{count}</span>
        {end && <span className="tools-end">{end}</span>}
      </div>
      <div id={panel} className="filter-panel" hidden={!open}>
        <label>
          {t("filters.watch")}
          <select
            value={filters.watch ?? ""}
            onChange={(e) => onChange({ ...filters, watch: WATCH.find((w) => w === e.target.value) })}
          >
            <option value="">{t("filters.any")}</option>
            {WATCH.map((w) => (
              <option key={w} value={w}>
                {t(`filters.watchOptions.${w}`)}
              </option>
            ))}
          </select>
        </label>
        <label>
          {t("filters.genre")}
          <select
            value={filters.genre ?? ""}
            onChange={(e) => onChange({ ...filters, genre: e.target.value || undefined })}
          >
            <option value="">{t("filters.any")}</option>
            {/* One chosen that's gone from the library stays a choice until it's taken off. */}
            {filters.genre && !genres.data?.items.some((g) => g.name === filters.genre) && (
              <option value={filters.genre}>{filters.genre}</option>
            )}
            {(genres.data?.items ?? []).map((g) => (
              <option key={g.name} value={g.name}>
                {g.name}
              </option>
            ))}
          </select>
        </label>
        <label>
          {t("filters.available")}
          <select
            value={filters.available ? "1" : ""}
            onChange={(e) => onChange({ ...filters, available: e.target.value === "1" ? true : undefined })}
          >
            <option value="">{t("filters.any")}</option>
            <option value="1">{t("filters.availableOnly")}</option>
          </select>
        </label>
      </div>
      {chosen.length > 0 && (
        <div className="filter-chips">
          {chosen.map(([key, value, name]) => (
            <button
              key={key}
              type="button"
              className="filter-chip"
              aria-label={t("filters.remove", { name, value })}
              onClick={() => without(key)}
            >
              {value}
              <Icon name="close" />
            </button>
          ))}
          {chosen.length > 1 && (
            <button
              type="button"
              className="link-button"
              onClick={() => {
                onChange({});
                toggle.current?.focus();
              }}
            >
              {t("filters.clear")}
            </button>
          )}
        </div>
      )}
    </>
  );
}
