// A work's title logo (specs/web.md#title-logos, DESIGN.md#title-logos):
// where the title sits on night or over art, its logo stands in for it.
// The heading keeps the title as text, for screen readers, while the logo
// shows; the logo is drawn, not read (alt="").
import { useEffect, useState, type CSSProperties } from "react";
import type { components } from "./schema";
import { srcSet } from "./pictures";
import "./logos.css";

type PictureInfo = components["schemas"]["PictureInfo"];
type LogoTone = components["schemas"]["LogoTone"];

/** The widths a logo is offered at, among the server's (a PNG each). */
export const logoWidths: readonly number[] = [480, 720, 1080, 1600];

/** How long a logo may keep the title waiting before it shows as text. */
const LOGO_WAIT_MS = 2000;

/**
 * The logo drawn for a work, or none: a dark one is never drawn over art
 * (the title shows as text), nor one whose size isn't known, as its box is
 * laid out from it before it comes.
 */
export function drawnLogo(work: { logo?: PictureInfo | null; logo_tone?: LogoTone | null }): PictureInfo | null {
  const logo = work.logo;
  if (!logo || work.logo_tone === "dark" || !logo.width || !logo.height) return null;
  return logo;
}

/**
 * How the logo is coming: `coming` holds its box, `shown` once decoded;
 * `text` when it kept the title waiting, `crossfade` when it came after
 * that, `failed` when it couldn't be had.
 */
type Arrival = "coming" | "shown" | "text" | "crossfade" | "failed";

/**
 * A title heading: the logo where the work has one to draw, else the title
 * as text. `sizes` is the logo's laid-out width, for the browser to choose
 * among its widths.
 */
export function TitleBox({
  as: Tag,
  className,
  title,
  logo,
  sizes,
}: {
  as: "h1" | "h2";
  className?: string;
  title: string;
  logo: PictureInfo | null;
  sizes: string;
}) {
  if (!logo) {
    return (
      <Tag className={className}>
        <bdi>{title}</bdi>
      </Tag>
    );
  }
  // A logo chosen anew comes as afresh.
  return <LogoTitle key={logo.address} as={Tag} className={className} title={title} logo={logo} sizes={sizes} />;
}

function LogoTitle({
  as: Tag,
  className,
  title,
  logo,
  sizes,
}: {
  as: "h1" | "h2";
  className?: string;
  title: string;
  logo: PictureInfo;
  sizes: string;
}) {
  const [arrival, setArrival] = useState<Arrival>("coming");
  useEffect(() => {
    const late = window.setTimeout(() => setArrival((now) => (now === "coming" ? "text" : now)), LOGO_WAIT_MS);
    return () => window.clearTimeout(late);
  }, []);
  const set = srcSet(logo.address, logo.width, logoWidths);
  return (
    <Tag className={[className, "title-box"].filter(Boolean).join(" ")} data-logo={arrival}>
      <span className="title-text">
        <bdi>{title}</bdi>
      </span>
      <img
        className="title-logo"
        src={logo.address}
        srcSet={set}
        sizes={set ? sizes : undefined}
        width={logo.width ?? undefined}
        height={logo.height ?? undefined}
        alt=""
        decoding="async"
        style={{ "--ratio": `${logo.width} / ${logo.height}` } as CSSProperties}
        onLoad={(event) => {
          const image = event.currentTarget;
          // Shown once decoded, so it fades in whole.
          const show = () => setArrival((now) => (now === "text" ? "crossfade" : now === "failed" ? now : "shown"));
          (image.decode?.() ?? Promise.resolve()).then(show, show);
        }}
        onError={() => setArrival("failed")}
      />
    </Tag>
  );
}
