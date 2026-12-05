// A region's tag, and telling twins apart by it (live.md#channels-and-feeds,
// DESIGN.md "A region is a tag"): kept apart from parts.tsx, so the player
// draws it without Settings' words.
import { t } from "../i18n";
import { cx } from "../ui";
import { regionName } from "./data";

/** A region as a small tag ("UK"), its name its title; groups without one have none. */
export function RegionTag({ region, className }: { region?: string | null; className?: string }) {
  if (!region) return null;
  return (
    <abbr
      title={regionName(region)}
      className={cx(
        "inline-block rounded-xs bg-well px-1.5 text-2xs leading-5 font-semibold tracking-wide text-ink-soft no-underline",
        className,
      )}
    >
      {region}
    </abbr>
  );
}

/** What telling a channel from its twin reads: its region, and whether another channel has its name from another region. */
export interface Twinned {
  region?: string | null;
  twin?: boolean;
}

/**
 * The region to show beside a channel's name (live.md#channels-and-feeds):
 * a twin's, as "BBC 1 HD" from UK and from CA are, except under a heading
 * of that region, which says it already.
 */
export function twinRegion(channel: Twinned, under?: string | null): string | null {
  return channel.twin && channel.region && !sameRegion(channel.region, under) ? channel.region : null;
}

/** Whether two region tags are one region: UK is GB, as providers write it (`names::region_is`). */
function sameRegion(a: string, b: string | null | undefined): boolean {
  const iso = (code: string) => (code.toUpperCase() === "UK" ? "GB" : code.toUpperCase());
  return !!b && iso(a) === iso(b);
}

/** A channel's name as read out, with a twin's region: "BBC 1 HD, United Kingdom". */
export function spokenName(channel: Twinned & { name: string }, under?: string | null): string {
  return regionedName(channel.name, twinRegion(channel, under));
}

/** A name as read out with a region, when there is one. */
export function regionedName(name: string, region: string | null | undefined): string {
  return region ? t("live:region.twin", { name, region: regionName(region) }) : name;
}
