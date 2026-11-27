// What Settings → Live TV's pages share (DESIGN.md#settings--live-tv): the
// four tabs with what needs a look, a channel's logo on its plate, the
// numbered step line, a region's tag, a checkbox that can be part-way, the
// facts under a card, a pill, and reordering by drag or by the arrows.
import { useQuery } from "@tanstack/react-query";
import { useEffect, useId, useRef, useState, type DragEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { NavLink } from "react-router";
import { count } from "../format";
import { connectionsQuery } from "../settings/tmdb";
import { Badge, cx, Icon, IconButton, type IconName } from "../ui";
import { adminGroupsQuery, guidesQuery, healthOf, initials, providersQuery, regionName, SD, sdAccountQuery } from "./data";

/** The icon of a provider's or a guide's kind. */
export function kindIcon(integration: string): IconName {
  switch (integration) {
    case "xtream":
      return "iptv";
    case "m3u":
      return "playlist";
    case "hdhomerun":
      return "antenna";
    case "xmltv":
      return "guide";
    default:
      return "guide";
  }
}

/** Providers, Guides, Channels and Groups, each with a count of what needs a look. */
export function LiveTabs() {
  const { t } = useTranslation("live");
  const providers = useQuery(providersQuery);
  const guides = useQuery(guidesQuery);
  const connections = useQuery(connectionsQuery);
  const groups = useQuery(adminGroupsQuery);
  const sd = connections.data?.items.find((c) => c.integration === SD);
  const account = useQuery({ ...sdAccountQuery(sd?.id ?? ""), enabled: Boolean(sd) });
  const byId = new Map((connections.data?.items ?? []).map((c) => [c.id, c]));
  const troubled = (providers.data?.items ?? []).filter((p) => p.refresh_error || healthOf(byId.get(p.id)).state === "trouble" || p.choosing).length;
  const guideTrouble =
    (guides.data?.items ?? []).filter((g) => g.refresh_error || healthOf(byId.get(g.id)).state === "trouble").length ||
    (account.data?.lapsed ? 1 : 0);
  const newGroups = (groups.data?.items ?? []).filter((g) => g.is_new).length;
  const tabs = [
    { to: "/settings/live-tv", label: t("tabs.providers"), count: troubled, said: t("tabs.troubleSaid", { count: troubled }) },
    { to: "/settings/live-tv/guides", label: t("tabs.guides"), count: guideTrouble, said: t("tabs.troubleSaid", { count: guideTrouble }) },
    { to: "/settings/live-tv/channels", label: t("tabs.channels") },
    { to: "/settings/live-tv/groups", label: t("tabs.groups"), count: newGroups, said: t("tabs.newSaid", { count: newGroups }) },
  ];
  return (
    <nav aria-label={t("tabs.label")} className="tabs -mx-gutter flex gap-1 overflow-x-auto border-b border-line px-gutter wide:mx-0 wide:px-0 [scrollbar-width:none]">
      {tabs.map((tab) => (
        <NavLink
          key={tab.to}
          to={tab.to}
          end={tab.to === "/settings/live-tv"}
          className={({ isActive }) =>
            cx(
              "-mb-px inline-flex min-h-11 shrink-0 items-center gap-2 border-b-2 px-3 text-md whitespace-nowrap no-underline",
              isActive ? "border-primary font-semibold text-primary-strong" : "border-transparent text-ink-soft hover:text-ink",
            )
          }
        >
          {tab.label}
          {tab.count ? (
            <Badge tone="count">
              <span aria-hidden="true">{count(tab.count)}</span>
              <span className="sr-only">{tab.said}</span>
            </Badge>
          ) : null}
        </NavLink>
      ))}
    </nav>
  );
}

/**
 * A channel's logo, fetched when it's first shown and drawn on a neutral
 * plate, so a white logo or a dark one reads in either theme (#272); its
 * initials on `tint` while there's none. Gray when the channel is offline.
 */
export function ChannelLogo(props: { id: string; name: string; logo: boolean; offline?: boolean; className?: string }) {
  const [failed, setFailed] = useState(false);
  const shown = props.logo && !failed;
  return (
    <span
      aria-hidden="true"
      className={cx(
        "inline-grid h-[30px] w-10 shrink-0 place-items-center overflow-hidden rounded-xs text-xs font-bold tracking-tight shadow-[inset_0_0_0_1px_var(--color-line)]",
        shown ? "live-plate p-0.5" : "bg-tint text-primary-strong",
        props.offline && "opacity-60 grayscale",
        props.className,
      )}
    >
      {shown ? (
        <img
          src={`/api/v1/live/channels/${props.id}/logo`}
          alt=""
          loading="lazy"
          decoding="async"
          onError={() => setFailed(true)}
          className="max-h-full max-w-full object-contain"
        />
      ) : (
        initials(props.name)
      )}
    </span>
  );
}

/** A numbered step line: done steps with a check, the one now marked. */
export function Steps({ steps, at }: { steps: string[]; at: number }) {
  const { t } = useTranslation("live");
  return (
    <ol aria-label={t("steps.label")} className="flex flex-wrap items-center gap-x-6 gap-y-2">
      {steps.map((step, n) => (
        <li
          key={step}
          aria-current={n === at ? "step" : undefined}
          className={cx("flex items-center gap-2 text-sm font-semibold", n === at ? "text-ink" : n < at ? "text-primary-strong" : "text-muted")}
        >
          <span
            className={cx(
              "grid size-7 place-items-center rounded-full text-xs tabular-nums",
              n === at ? "bg-primary text-on-night" : n < at ? "bg-tint text-primary-strong" : "bg-well text-ink-soft",
            )}
          >
            {n < at ? <Icon name="check" className="size-4" /> : n + 1}
            {n < at && <span className="sr-only">{t("steps.done")}</span>}
          </span>
          {step}
        </li>
      ))}
    </ol>
  );
}

/** A region as a small tag ("UK"), its name its title; groups without one have none. */
export function RegionTag({ region, className }: { region?: string | null; className?: string }) {
  if (!region) return null;
  return (
    <abbr
      title={regionName(region)}
      className={cx("inline-block rounded-xs bg-well px-1.5 text-2xs leading-5 font-semibold tracking-wide text-ink-soft no-underline", className)}
    >
      {region}
    </abbr>
  );
}

/** A checkbox that can be part-way (some of a region's groups). */
export function TriBox(props: { checked: boolean; mixed: boolean; label: string; onChange: (checked: boolean) => void; disabled?: boolean; className?: string }) {
  const box = useRef<HTMLInputElement>(null);
  useEffect(() => {
    if (box.current) box.current.indeterminate = props.mixed;
  }, [props.mixed]);
  return (
    <input
      ref={box}
      type="checkbox"
      aria-label={props.label}
      aria-checked={props.mixed ? "mixed" : props.checked}
      checked={props.checked}
      disabled={props.disabled}
      onChange={(event) => props.onChange(event.target.checked)}
      className={cx("size-5 shrink-0 cursor-pointer accent-primary pointer-coarse:size-6", props.className)}
    />
  );
}

/** A small rounded label: a state on `well` (with its icon), a warning on `caution-soft`, a good one on `tint`. */
export function Pill({ tone = "well", icon, children }: { tone?: "well" | "caution" | "ok"; icon?: IconName; children: ReactNode }) {
  return (
    <span
      className={cx(
        "inline-flex items-center gap-1.5 rounded-full px-2.5 py-0.5 text-xs font-semibold whitespace-nowrap",
        tone === "caution" ? "bg-caution-soft text-caution" : tone === "ok" ? "bg-tint-soft text-primary-strong" : "bg-well text-ink-soft",
      )}
    >
      {icon && <Icon name={icon} className="size-3.5" />}
      {children}
    </span>
  );
}

/** A card's facts: a term, and what it is. */
export function Facts({ items }: { items: { term: string; value: ReactNode }[] }) {
  return (
    <dl className="grid gap-x-6 gap-y-2 text-base sm:grid-cols-[max-content_minmax(0,1fr)]">
      {items.map((item) => (
        <div key={item.term} className="contents">
          <dt className="text-sm font-semibold text-ink-soft sm:pt-0.5">{item.term}</dt>
          <dd className="min-w-0 text-ink max-sm:mb-1">{item.value}</dd>
        </div>
      ))}
    </dl>
  );
}

/** Text in the face for what a provider sent as it is (a group's own name, a feed's). */
export function Sent({ children }: { children: ReactNode }) {
  return <span className="font-mono text-sm [overflow-wrap:anywhere]">{children}</span>;
}

/**
 * Reordering a list: each row has a grip to drag by and Move up and Move
 * down for the keyboard (DESIGN.md#focus-and-keyboard). `onMove` gets the
 * list's ids in their new order.
 */
export function useReorder(ids: readonly string[], onMove: (order: string[]) => void) {
  const [dragging, setDragging] = useState<string | null>(null);
  const [over, setOver] = useState<string | null>(null);
  const moved = (from: string, to: string) => {
    if (from === to) return;
    const order = ids.filter((id) => id !== from);
    const at = order.indexOf(to);
    const before = ids.indexOf(from) > ids.indexOf(to);
    order.splice(before ? at : at + 1, 0, from);
    onMove(order);
  };
  return {
    dragging,
    over,
    /** By one place, with the arrows. */
    by(id: string, step: number) {
      const at = ids.indexOf(id);
      const to = ids[at + step];
      if (to !== undefined) moved(id, to);
    },
    /** What a row takes, to be dragged and dropped on. */
    row(id: string) {
      return {
        onDragOver: (event: DragEvent) => {
          if (!dragging) return;
          event.preventDefault();
          if (over !== id) setOver(id);
        },
        onDrop: (event: DragEvent) => {
          event.preventDefault();
          if (dragging) moved(dragging, id);
          setDragging(null);
          setOver(null);
        },
      };
    },
    /** What the grip takes. */
    grip(id: string) {
      return {
        draggable: true,
        onDragStart: (event: DragEvent) => {
          event.dataTransfer.effectAllowed = "move";
          event.dataTransfer.setData("text/plain", id);
          setDragging(id);
        },
        onDragEnd: () => {
          setDragging(null);
          setOver(null);
        },
      };
    },
  };
}

/** The grip a row is dragged by: for the pointer only, the arrows beside it are for the keyboard. */
export function Grip(props: { draggable: boolean; onDragStart: (event: DragEvent) => void; onDragEnd: () => void; title: string }) {
  return (
    <span {...props} aria-hidden="true" className="grid h-10 w-6 shrink-0 cursor-grab place-items-center text-muted active:cursor-grabbing max-sm:hidden">
      <Icon name="grip" className="size-5 stroke-[2.6]" />
    </span>
  );
}

/** Move up and Move down, beside a grip. */
export function MoveButtons(props: { name: string; first: boolean; last: boolean; busy?: boolean; onMove: (by: number) => void }) {
  const { t } = useTranslation("live");
  return (
    <div role="group" aria-label={t("order.place", { name: props.name })} className="flex shrink-0 gap-0.5">
      <IconButton icon="up" label={t("order.up", { name: props.name })} disabled={props.first || props.busy} onClick={() => props.onMove(-1)} className="pointer-coarse:size-11" />
      <IconButton icon="down" label={t("order.down", { name: props.name })} disabled={props.last || props.busy} onClick={() => props.onMove(1)} className="pointer-coarse:size-11" />
    </div>
  );
}

/** A disclosure's chevron, turned when it's open. */
export function Chevron({ open }: { open: boolean }) {
  return <Icon name="down" className={cx("size-[18px] text-muted transition-transform duration-200 motion-reduce:transition-none", open && "rotate-180")} />;
}

/** A search field that says what's typed once typing pauses. */
export function useTyped(initial = "", wait = 300): [string, string, (text: string) => void] {
  const [typed, setTyped] = useState(initial);
  const [settled, setSettled] = useState(initial);
  useEffect(() => {
    const timer = setTimeout(() => setSettled(typed), wait);
    return () => clearTimeout(timer);
  }, [typed, wait]);
  return [typed, settled, setTyped];
}

/** An id for a heading or a hint, stable for the component. */
export function useIds(...names: string[]): Record<string, string> {
  const base = useId();
  return Object.fromEntries(names.map((name) => [name, `${base}-${name}`]));
}
