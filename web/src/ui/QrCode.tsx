// A QR code (DESIGN.md#signing-in-safely, #boshs-address): an authenticator
// app's key, or the check from away's page, with its encoder loaded only
// when one is drawn.
import { useEffect, useState } from "react";

/** `text` as a QR code: dark modules on white, with its quiet zone, whatever the theme. */
export function QrCode({ text, label }: { text: string; label: string }) {
  const [path, setPath] = useState<{ text: string; d: string; size: number } | null>(null);
  useEffect(() => {
    let live = true;
    void import("uqr").then(
      ({ encode }) => {
        const qr = encode(text, { ecc: "M", border: 0 });
        const parts: string[] = [];
        // eslint-disable-next-line bosh/no-literal-words -- an SVG path: a square for each dark module
        qr.data.forEach((row, y) => row.forEach((dark, x) => dark && parts.push(`M${x} ${y}h1v1h-1z`)));
        if (live) setPath({ text, d: parts.join(""), size: qr.size });
      },
      () => {
        // Its encoder couldn't load: what's beside it in words does.
        if (live) setPath({ text, d: "", size: 0 });
      },
    );
    return () => {
      live = false;
    };
  }, [text]);
  if (path?.text !== text) return <div className="size-44 shrink-0 rounded-md bg-[#fff]" />;
  if (!path.d) return null;
  // Four modules of quiet zone, as scanners expect.
  const box = path.size + 8;
  return (
    <svg
      role="img"
      aria-label={label}
      viewBox={`-4 -4 ${box} ${box}`}
      shapeRendering="crispEdges"
      className="size-44 shrink-0 rounded-md bg-[#fff]"
    >
      <path d={path.d} fill="#000" />
    </svg>
  );
}
