// Asking it's you before a change (DESIGN.md#signing-in-safely, "Asking
// it's you"): after the password, the second step where two-step is on.
// The app's code ("A recovery code works too.") with a quiet Use a passkey
// instead; or, with passkeys only or the app stopped, Use a passkey over a
// recovery code field. A passkey is offered only where passkeys work and
// the account has one.
import { useState, type Ref } from "react";
import { useTranslation } from "react-i18next";
import { Failure } from "../api";
import { usePasskeysWhere, provePasskey } from "../passkeys/data";
import { canceled } from "../passkeys/webauthn";
import { usePasskeyWindow } from "../passkeys/window";
import { OrRule } from "../sso/parts";
import { Button } from "../ui";
import { CodeField } from "./CodeField";

/** The browser's answer for one of the account's passkeys, as sent with a change. */
export type PasskeyAnswer = Record<string, unknown>;

/** What a passkey refused says, for the form it was used in; none when it's another refusal. */
export function passkeyProblem(error: unknown): string | undefined {
  return error instanceof Failure && error.code === "passkey_refused" ? error.message : undefined;
}

/**
 * Using one of the account's passkeys to confirm it's the person: whether
 * it's offered here (`hasPasskeys`, and passkeys work at this page), and
 * asking for it, which gives the answer to `use`; when none was used, `said`
 * says so. `clear` forgets that, as another way is tried or the form is
 * closed, and closes the browser's window if it's open: nothing is sent then.
 */
export function usePasskeyStep(hasPasskeys: boolean) {
  const { t } = useTranslation("signin");
  const where = usePasskeysWhere();
  const browser = usePasskeyWindow();
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<string | null>(null);
  const ask = async (use: (passkey: PasskeyAnswer) => void) => {
    const signal = browser.open();
    setSaid(null);
    setBusy(true);
    try {
      // Sent before it's no longer busy, so a form never looks idle between the two.
      use(await provePasskey(signal));
    } catch (error) {
      if (signal.aborted) return;
      setSaid(canceled(error) ? t("passkeys.noneUsedHere") : error instanceof Error ? error.message : String(error));
    } finally {
      if (!signal.aborted) setBusy(false);
    }
  };
  const clear = () => {
    browser.close();
    setBusy(false);
    setSaid(null);
  };
  return {
    offered: hasPasskeys && !!where?.usable,
    busy,
    said,
    ask: (use: (passkey: PasskeyAnswer) => void) => void ask(use),
    clear,
  };
}

/** The second step's field and passkey button: `appWorks` asks the app's code, else a recovery code. */
export function SecondStepPart(props: {
  appWorks: boolean;
  passkey: { offered: boolean; busy: boolean; said: string | null; onUse: () => void };
  value: string;
  onChange: (value: string) => void;
  error?: string;
  locked?: boolean;
  busy?: boolean;
  fieldRef?: Ref<HTMLInputElement>;
}) {
  const { t } = useTranslation(["signin", "confirm"]);
  const { passkey } = props;
  const said = passkey.said && (
    <p role="alert" className="text-sm font-medium text-danger">
      {passkey.said}
    </p>
  );
  const field = (
    <CodeField
      ref={props.fieldRef}
      label={props.appWorks ? t("twoStep.appLabel") : t("twoStep.recoveryLabel")}
      hint={props.appWorks ? t("confirm:recoveryWorks") : undefined}
      value={props.value}
      error={props.error}
      locked={props.locked}
      busy={props.busy || passkey.busy}
      onChange={props.onChange}
    />
  );
  if (props.appWorks)
    return (
      <div className="flex flex-col gap-2">
        {field}
        {passkey.offered && (
          <div>
            <Button
              kind="quiet"
              icon="passkey"
              className="-ml-2"
              busy={passkey.busy && t("passkeys.waiting")}
              onClick={passkey.onUse}
            >
              {t("passkeys.useInstead")}
            </Button>
          </div>
        )}
        {said}
      </div>
    );
  return (
    <div className="flex flex-col gap-3">
      {passkey.offered && (
        <>
          <div>
            <Button
              kind="secondary"
              icon="passkey"
              busy={passkey.busy && t("passkeys.waiting")}
              onClick={passkey.onUse}
            >
              {t("passkeys.use")}
            </Button>
          </div>
          {said}
          <OrRule />
        </>
      )}
      {field}
      {!passkey.offered && said}
    </div>
  );
}
