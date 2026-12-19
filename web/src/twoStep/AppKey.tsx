// Setting up an authenticator app (DESIGN.md#signing-in-safely): the QR
// code beside the key, with Copy, and on a touch screen, where the QR code
// can't be scanned, "Open in your authenticator app" (an `otpauth:` link).
// The QR code is drawn here, from the `otpauth://` address the server gives,
// with its encoder loaded only when one is drawn.
import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button } from "../ui";
import { groupedKey, type NewApp } from "./data";

/** The `otpauth://` address as a QR code: dark modules on white, with its quiet zone, whatever the theme. */
function QrCode({ text, label }: { text: string; label: string }) {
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
        // Its encoder couldn't load: the key alone, below, does.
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

/** The QR code, and the key to type in its place, with Copy; the app's own link on a touch screen. */
export function AppKey({ app, keyLabel }: { app: NewApp; keyLabel: string }) {
  const { t } = useTranslation("signin");
  const [copied, setCopied] = useState("");
  const keyId = useId();
  const copy = async () => {
    setCopied("");
    try {
      await navigator.clipboard.writeText(app.secret);
      setCopied(t("twoStep.keyCopied"));
    } catch {
      setCopied(t("twoStep.copyFailed"));
    }
  };
  return (
    <div className="flex flex-wrap items-start gap-x-6 gap-y-4">
      <QrCode text={app.uri} label={t("twoStep.qrLabel")} />
      <div className="flex min-w-0 flex-1 basis-56 flex-col gap-1.5">
        <span className="text-sm font-semibold text-ink-soft" id={keyId}>
          {keyLabel}
        </span>
        <div className="flex flex-wrap items-center gap-2">
          <code
            aria-labelledby={keyId}
            className="min-w-0 rounded-sm bg-well px-3 py-2 font-mono text-base tracking-[0.04em] [overflow-wrap:anywhere] select-all"
          >
            {groupedKey(app.secret)}
          </code>
          <Button kind="secondary" icon="copy" onClick={() => void copy()}>
            {t("twoStep.copy")}
          </Button>
        </div>
        <p role="status" className="min-h-5 text-sm text-muted">
          {copied}
        </p>
        <a
          href={app.uri}
          className="hidden self-start text-sm font-medium text-primary-strong pointer-coarse:inline-block"
        >
          {t("twoStep.openInApp")}
        </a>
      </div>
    </div>
  );
}
