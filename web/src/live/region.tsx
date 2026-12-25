// Regions, as providers write them before a name: a region's name, its
// tag, and telling twins apart by it (live.md#channels-and-feeds,
// DESIGN.md "A region is a tag"). Kept apart from data.ts and parts.tsx, so
// the player draws a tag without Settings' words.
import countries from "../../../crates/live/src/countries.txt?raw";
import { caseless } from "../caseless";
import { t } from "../i18n";
import { countryName } from "../names";
import { cx } from "../ui";

/**
 * Each country's ISO 3166-1 alpha-2 code by the others providers write (CAN
 * for CA, UK for GB), from the server's own list (`names::country_of`).
 */
const alphaTwo = new Map([
  ["UK", "GB"],
  ...countries
    .trim()
    .split(/\s+/)
    .map((pair): [string, string] => [pair.slice(3), pair.slice(0, 2)]),
]);

/** A region's tag as its country's alpha-2 code ("CAN" is CA); the tag where it's no country's. */
function countryOf(region: string): string {
  return alphaTwo.get(region) ?? region;
}

/** Whether a tag may be a quality or a word ("SD| Movies"), so is never taken for a country (`names::is_country_code`). */
const isWord = (region: string) => region === "SD" || region === "TV";

/** A region's name from its tag ("UK" is the United Kingdom, "CAN" Canada); the tag where it's no country's. */
export function regionName(code: string | null | undefined): string {
  if (!code) return t("live:region.none");
  return isWord(code) ? code : countryName(countryOf(code));
}

/** The names of regions listed together: with its tag where two are named alike, "Serbia (YU)" and "Serbia (RS)". */
export function regionNames(regions: readonly string[]): (region: string) => string {
  const once = new Set<string>();
  const again = new Set<string>();
  for (const name of regions.map(regionName)) (once.has(name) ? again : once).add(name);
  return (region) => {
    const name = regionName(region);
    return again.has(name) ? taggedName(name, region) : name;
  };
}

/**
 * What two regions share when they're one, however providers write it ("CAN" and "CA"). A tag that may be a word
 * has one of its own, never its country's ("SD" and "SDN" are two).
 */
function regionKey(region: string): string {
  return isWord(region) ? region.toLowerCase() : countryOf(region);
}

/**
 * Each region's groups, in the order given, the groups without a region last. A country written more than one way
 * is one region, by the shortest, as the server has it for a choice (`Live::choice`).
 */
export function byRegion<G extends { region?: string | null }>(
  groups: readonly G[],
): { region: string; groups: G[] }[] {
  const rows = new Map<string, { region: string; groups: G[] }>();
  for (const group of groups) {
    const region = group.region ?? "";
    const key = region && regionKey(region);
    const row = rows.get(key);
    if (!row) rows.set(key, { region, groups: [group] });
    else {
      row.groups.push(group);
      if (region.length < row.region.length || (region.length === row.region.length && region < row.region))
        row.region = region;
    }
  }
  return [...rows.values()].sort((a, b) => Number(!a.region) - Number(!b.region));
}

/**
 * The tags that tell apart groups listed together where the list doesn't say their region, or is their region's:
 * a group's own, as its provider writes it, where another of its name has another ("CA| Sport" and "CAN| Sport" are
 * both "Sport" in Canada's); null for every other.
 */
export function tagsWhereAlike<G extends { name: string; region?: string | null }>(
  groups: readonly G[],
): (group: G) => string | null {
  const tags = new Map<string, Set<string>>();
  for (const { name, region } of groups) {
    const alike = caseless(name);
    tags.set(alike, (tags.get(alike) ?? new Set()).add(region ?? ""));
  }
  return ({ name, region }) => (region && (tags.get(caseless(name))?.size ?? 0) > 1 ? region : null);
}

/** A name in words alone, with its tag where it has one shown: "Sport (CAN)", "Serbia (RS)". */
export function taggedName(name: string, tag: string | null | undefined): string {
  return tag ? t("live:region.tagged", { name, tag }) : name;
}

/**
 * Whether a region, or a group in it, answers what was typed: a region by its name or its country's code (US finds
 * one written USA), a group by its name, whatever their case, Turkish's dotted and dotless i alike ("türkiye" finds
 * "TÜRKİYE").
 */
export function finds(find: string, region: string, name?: string): boolean {
  const q = caseless(find.trim());
  if (!q) return true;
  if (name !== undefined) return caseless(name).includes(q);
  return (
    caseless(regionName(region)).includes(q) ||
    (!isWord(region) && countryOf(find.trim().toUpperCase()) === countryOf(region))
  );
}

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

/** Whether two region tags are one country, however providers write it. */
export function sameRegion(a: string, b: string | null | undefined): boolean {
  return !!b && regionKey(a) === regionKey(b);
}

/** A channel's name as read out, with a twin's region: "BBC 1 HD, United Kingdom". */
export function spokenName(channel: Twinned & { name: string }, under?: string | null): string {
  return regionedName(channel.name, twinRegion(channel, under));
}

/** A name as read out with a region, when there is one. */
export function regionedName(name: string, region: string | null | undefined): string {
  return region ? t("live:region.twin", { name, region: regionName(region) }) : name;
}
