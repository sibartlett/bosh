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
 * asking for it, `null` when none was used, said in `said`.
 */
export function usePasskeyStep(hasPasskeys: boolean) {
  const { t } = useTranslation("signin");
  const where = usePasskeysWhere();
  const [busy, setBusy] = useState(false);
  const [said, setSaid] = useState<string | null>(null);
  const ask = async (): Promise<PasskeyAnswer | null> => {
    setSaid(null);
    setBusy(true);
    try {
      return await provePasskey();
    } catch (error) {
      setSaid(canceled(error) ? t("passkeys.noneUsedHere") : error instanceof Error ? error.message : String(error));
      return null;
    } finally {
      setBusy(false);
    }
  };
  return { offered: hasPasskeys && !!where?.usable, busy, said, ask, clear: () => setSaid(null) };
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
          <p className="flex items-center gap-3 text-sm text-muted" aria-hidden>
            <span className="h-px flex-1 bg-line" />
            {t("or")}
            <span className="h-px flex-1 bg-line" />
          </p>
        </>
      )}
      {field}
      {!passkey.offered && said}
    </div>
  );
}
