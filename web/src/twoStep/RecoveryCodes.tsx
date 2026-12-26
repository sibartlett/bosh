// Recovery codes, shown once (DESIGN.md#signing-in-safely): ten, in two
// columns on `well`, mono, with Copy, Print and "I've kept them". Print
// prints only the codes (a print stylesheet applied for that print alone);
// a TV has no Print. Nothing saves them to a file.
import { useQueryClient } from "@tanstack/react-query";
import { useEffect, useState, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import type { Me } from "../api";
import { useTvMode } from "../shell/tv";
import { Button, cx } from "../ui";
import { forgetCodesLost } from "./data";
import "./twoStep.css";

/** The codes and their buttons; `done` is "I've kept them". */
export function RecoveryCodes(props: { codes: string[]; done: ReactNode; className?: string }) {
  const { t } = useTranslation("signin");
  const tv = useTvMode();
  const [said, setSaid] = useState("");
  const client = useQueryClient();
  // Shown some, they need no others for any lost before.
  useEffect(() => {
    const me = client.getQueryData<Me>(["me"]);
    if (me) forgetCodesLost(me.account.id);
  }, [client, props.codes]);
  // The print's own look goes once it's printed (or the page leaves).
  useEffect(() => () => document.body.classList.remove("printing-codes"), []);
  const copy = async () => {
    setSaid("");
    try {
      await navigator.clipboard.writeText(props.codes.join("\n"));
      setSaid(t("twoStep.codes.copied", { count: props.codes.length }));
    } catch {
      setSaid(t("twoStep.copyFailed"));
    }
  };
  const print = () => {
    document.body.classList.add("printing-codes");
    window.addEventListener("afterprint", () => document.body.classList.remove("printing-codes"), { once: true });
    window.print();
  };
  return (
    <div className={cx("flex flex-col gap-4", props.className)}>
      <ol
        aria-label={t("twoStep.codes.label")}
        className="recovery-codes grid grid-cols-[repeat(auto-fit,minmax(min(21ch,100%),1fr))] gap-x-8 gap-y-2 rounded-md bg-well px-5 py-4 font-mono text-base tracking-[0.04em]"
      >
        {props.codes.map((code) => (
          <li key={code} className="whitespace-nowrap">
            {code}
          </li>
        ))}
      </ol>
      <p role="status" className="sr-only">
        {said}
      </p>
      <div className="flex flex-wrap items-center gap-3">
        <Button kind="secondary" icon="copy" onClick={() => void copy()}>
          {t("twoStep.codes.copy")}
        </Button>
        {!tv && (
          <Button kind="secondary" icon="printer" onClick={print}>
            {t("twoStep.codes.print")}
          </Button>
        )}
        {/* On phones, a full-width row of its own under Copy and Print. */}
        <span className="max-wide:basis-full wide:ml-auto max-wide:[&>button]:w-full">{props.done}</span>
      </div>
      {said && (
        <p aria-hidden="true" className="-mt-2 text-sm text-muted">
          {said}
        </p>
      )}
    </div>
  );
}
