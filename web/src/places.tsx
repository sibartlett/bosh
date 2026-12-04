// Places for addresses (specs/ops.md#places-for-addresses,
// DESIGN.md#places-for-addresses): where an address is, said beside it.
// The server says the kind and the country's code; the country is named
// here, in the person's language. The address always stays, in mono.
import type { ReactElement } from "react";
import { Trans, useTranslation } from "react-i18next";
import { locale, t } from "./i18n";
import type { components } from "./schema";
import { cx } from "./ui/cx";

export type Place = components["schemas"]["PlaceView"];
type PlacesBy = components["schemas"]["PlacesByView"];

/** A country's name in the person's language; its code when the browser has none. */
export function countryName(code: string): string {
  try {
    return new Intl.DisplayNames([locale()], { type: "region" }).of(code) ?? code;
  } catch {
    return code;
  }
}

/**
 * Where an address is, in words: "Portugal", "Private network",
 * "Tailscale", "Away from home". `home` words the home network as the page
 * does: "Home network" in lists, "Home" on a pill.
 */
export function placeName(place: Place | null | undefined, home?: string): string {
  switch (place?.kind) {
    case "home":
      return home ?? t("common:places.home");
    case "private":
      return place.network === "tailscale" ? t("common:places.tailscale") : t("common:places.private");
    case "country":
      return place.country ? countryName(place.country) : t("common:places.away");
    default:
      return t("common:places.away");
  }
}

/**
 * "Portugal · 203.0.113.42": the place first, then the address in mono,
 * the dot and the address kept together when the line wraps. `strong`
 * puts a place away from home in semibold (Quick Connect).
 */
export function PlaceLine(props: {
  place: Place | null | undefined;
  address: string | null | undefined;
  home?: string;
  strong?: boolean;
}) {
  const name = placeName(props.place, props.home);
  const away = props.place?.kind !== "home";
  return (
    <>
      {props.strong && away ? <strong className="font-semibold text-ink">{name}</strong> : name}
      {props.address ? (
        <span className="whitespace-nowrap">
          {" · "}
          <span className="font-mono">{props.address}</span>
        </span>
      ) : null}
    </>
  );
}

/** The credit of the first place that has one: one list is in use at a time. */
function creditOf(places: readonly (Place | null | undefined)[]): PlacesBy | null {
  return places.find((p) => p?.kind === "country" && p.places_by)?.places_by ?? null;
}

/**
 * The quiet line that closes a list or section showing a country: the
 * list's maker asks for it on each page that shows its places. Nothing
 * when no country shows.
 */
export function PlacesCredit(props: { places: readonly (Place | null | undefined)[]; className?: string }) {
  const { t } = useTranslation("common");
  const by = creditOf(props.places);
  if (!by) return null;
  const words: ReactElement = by.link ? (
    <a href={by.link} target="_blank" rel="noopener noreferrer" className="underline underline-offset-2">
      {by.text}
    </a>
  ) : (
    <span>{by.text}</span>
  );
  return (
    <p className={cx("text-xs text-muted", props.className)}>
      <Trans t={t} i18nKey="places.credit" components={{ by: words }} />
    </p>
  );
}
