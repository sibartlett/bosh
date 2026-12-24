// Setting up an authenticator app (DESIGN.md#signing-in-safely): the QR
// code beside the key, with Copy, and on a touch screen, where the QR code
// can't be scanned, "Open in your authenticator app" (an `otpauth:` link).
// The QR code is drawn from the `otpauth://` address the server gives.
import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Button, QrCode } from "../ui";
import { groupedKey, type NewApp } from "./data";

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
          className="tap-room hidden self-start text-sm font-medium text-primary-strong pointer-coarse:inline-block"
        >
          {t("twoStep.openInApp")}
        </a>
      </div>
    </div>
  );
}
