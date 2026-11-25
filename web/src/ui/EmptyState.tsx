import type { ReactNode } from "react";
import { cx } from "./cx";
import { Icon, type IconName } from "./Icon";

/**
 * Something missing (DESIGN.md#empty-loading-error-and-offline): a drawn
 * icon in a `tint-soft` chip, a heading saying what's missing, a line on
 * how it fills, and the action for those who can take it. Where it's the
 * whole page, its heading is the page's `h1`.
 */
export function EmptyState(props: {
  icon: IconName;
  title: string;
  children?: ReactNode;
  action?: ReactNode;
  level?: 1 | 2;
  className?: string;
}) {
  const Heading = props.level === 1 ? "h1" : "h2";
  return (
    <section
      className={cx("flex flex-col items-center gap-3 rounded-lg bg-sunken px-6 py-12 text-center", props.className)}
    >
      <span className="grid size-14 place-items-center rounded-full bg-tint-soft text-primary-soft">
        <Icon name={props.icon} className="size-7" />
      </span>
      <Heading className="font-display text-heading">{props.title}</Heading>
      {props.children && <div className="max-w-[36rem] text-base text-ink-soft">{props.children}</div>}
      {props.action && <div className="mt-2">{props.action}</div>}
    </section>
  );
}
