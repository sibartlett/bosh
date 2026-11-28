// A channel's logo on its plate, shared by Settings → Live TV, the guide
// and the player; apart from the rest of parts.tsx so the player, loaded on
// demand, doesn't bring Settings' words with it.
import { useState } from "react";
import { cx } from "../ui";
import { initials } from "./data";

/**
 * A channel's logo, fetched when it's first shown and drawn on a neutral
 * plate, so a white logo or a dark one reads in either theme (#272); its
 * initials on `tint` while there's none. Gray when the channel is offline.
 */
export function ChannelLogo(props: { id: string; name: string; logo: boolean; offline?: boolean; className?: string }) {
  // The channel whose logo failed: one drawn in its place has its own.
  const [failed, setFailed] = useState<string | null>(null);
  const shown = props.logo && failed !== props.id;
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
          onError={() => setFailed(props.id)}
          className="max-h-full max-w-full object-contain"
        />
      ) : (
        initials(props.name)
      )}
    </span>
  );
}
