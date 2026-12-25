// A channel's logo on its plate, shared by Settings → Live TV, the guide
// and the player; apart from the rest of parts.tsx so the player, loaded on
// demand, doesn't bring Settings' words with it.
import { useContext, useReducer, useState, type CSSProperties } from "react";
import type { components } from "../schema";
import { cx } from "../ui";
import { initials } from "./data";
import { ChannelLogoUrl } from "./logoUrl";
import "./logo.css";

export type LogoPlate = components["schemas"]["LogoPlate"];

/**
 * The plates the server has said, by channel, so a logo drawn where its
 * channel's view isn't to hand (a recording, the cast remote) sits on the
 * same plate as in the guide.
 */
const plates = new Map<string, LogoPlate>();

/**
 * Whether each channel's logo is filled to its corners, with its size, as
 * read the first time it loaded: a guide scrolled back draws its corners at
 * once and doesn't read them again. One of another size is another logo.
 */
const read = new Map<string, { w: number; h: number; box: boolean }>();

let corners: CanvasRenderingContext2D | null | undefined;

/**
 * Whether a picture is filled to all four corners (a box of its own, as
 * every JPEG is); not where its pixels can't be read.
 */
function filled(img: HTMLImageElement, w: number, h: number): boolean {
  corners ??= Object.assign(document.createElement("canvas"), { width: 4, height: 1 }).getContext("2d", {
    willReadFrequently: true,
  });
  if (!corners) return false;
  corners.clearRect(0, 0, 4, 1);
  try {
    [
      [0, 0],
      [w - 1, 0],
      [0, h - 1],
      [w - 1, h - 1],
    ].forEach(([x, y], i) => corners!.drawImage(img, x!, y!, 1, 1, i, 0, 1, 1));
    const { data } = corners.getImageData(0, 0, 4, 1);
    return [3, 7, 11, 15].every((alpha) => data[alpha]! >= 250);
  } catch {
    // Another site's picture (ChannelLogoUrl's), which a page may not read, nor this canvas again.
    corners = undefined;
    return false;
  }
}

/**
 * A channel's logo, fetched when it's first shown and fitted whole in an
 * 8:5 plate (DESIGN.md#live-tv, "Channel logos"): the picture placed with
 * both its width and height set, inset by 7% of the plate, so it's never
 * cropped, whatever box it's in. The plate follows the logo, as the server
 * read it from the logo's edge: the theme's night surface for a white
 * logo, its light plate for dark ink, its panel for colors, the mid gray
 * for one edged in both (and until it's known). Its initials on `tint`
 * while there's none. A logo filled to its corners has them rounded as the
 * plate's are, so it reads as a badge, not as a picture cut off. Gray when
 * the channel is offline. Its width is the `--logo-w` its place sets (48px
 * when none does).
 */
export function ChannelLogo(props: {
  id: string;
  name: string;
  logo: boolean;
  plate?: LogoPlate | null;
  offline?: boolean;
  className?: string;
}) {
  // The channel whose logo failed: one drawn in its place has its own.
  const [failed, setFailed] = useState<string | null>(null);
  const logoUrl = useContext(ChannelLogoUrl);
  const shown = props.logo && failed !== props.id;
  // Said here: kept for the places that can't say it. Not known (null, as a
  // view fetched before the server read it says) or not said: as kept, so
  // an older view doesn't undo what a newer one said. A logo that changes
  // keeps its old plate here only while its old picture is cached too (a day).
  if (props.plate) plates.set(props.id, props.plate);
  const plate = props.plate ?? plates.get(props.id) ?? "mid";
  const known = read.get(props.id);
  const [, redraw] = useReducer((times: number) => times + 1, 0);
  return (
    <span
      aria-hidden="true"
      className={cx(
        "live-logo inline-grid shrink-0 place-items-center rounded-xs text-xs font-bold tracking-tight shadow-[inset_0_0_0_1px_var(--color-line)]",
        shown ? `has-art plate-${plate}` : "bg-tint text-primary-strong",
        props.offline && "opacity-60 grayscale",
        props.className,
      )}
    >
      {shown ? (
        <img
          src={logoUrl?.(props.id) ?? `/api/v1/live/channels/${props.id}/logo`}
          alt=""
          loading="lazy"
          decoding="async"
          className={known?.box ? "is-box" : undefined}
          style={known?.box ? ({ "--ratio": known.w / known.h } as CSSProperties) : undefined}
          onLoad={(event) => {
            const img = event.currentTarget;
            const { naturalWidth: w, naturalHeight: h } = img;
            let now = read.get(props.id);
            if (now?.w !== w || now.h !== h) {
              // One edged in white or in dark ink, as the server read it, is no box: its pixels aren't read again.
              const edged = plate === "dark" || plate === "light";
              now = { w, h, box: !edged && filled(img, w, h) };
              read.set(props.id, now);
            }
            // Read now, or by the same channel's logo in another place since this was drawn.
            if (now !== known && (now.box || known?.box)) redraw();
          }}
          onError={() => setFailed(props.id)}
        />
      ) : (
        initials(props.name)
      )}
    </span>
  );
}
