// Signing in with a passkey by itself (DESIGN.md#signing-in-safely, "The
// sign-in page"): Sign in with a passkey among the ways in, only where the
// page is open at the address passkeys belong to, and saved passkeys
// offered as the name field is focused (`autocomplete="username
// webauthn"`). It ends signed in, or with what to say above the ways in.
import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { api, call, Failure, type Me } from "../api";
import { useSignIn } from "../signin/session";
import { way } from "../signin/tailscale";
import { cx, Icon, Spinner, type NoticeTone } from "../ui";
import { askPasskey, autofillOffered, canceled } from "./webauthn";
import { usePasskeyWindow } from "./window";

export type PasskeySaid = { tone: NoticeTone; title: string };

/** How long the name field's offer waits on one challenge before asking for another. */
const AUTOFILL_RENEWED_MS = 4 * 60 * 1000;

/**
 * A passkey's sign-in: `start` for the button; the name field's offer runs
 * by itself while `offering`, and again after each try.
 */
export function usePasskeySignIn(props: { offering: boolean; onSignedIn: (me: Me) => void; onTry: () => void }) {
  const { t } = useTranslation("signin");
  const [waiting, setWaiting] = useState(false);
  const [said, setSaid] = useState<PasskeySaid | null>(null);
  const [round, setRound] = useState(0);
  const browser = usePasskeyWindow();
  const autofill = useRef<AbortController | null>(null);
  const renew = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);
  const signIn = useSignIn(
    (body: { id: string; credential: Record<string, unknown> }) => call(api.POST("/api/v1/auth/passkey", { body })),
    props.onSignedIn,
  );
  const refused = (error: unknown) => {
    if (canceled(error)) return setSaid({ tone: "trouble", title: t("passkeys.noneUsed") });
    setSaid({ tone: "problem", title: error instanceof Error ? error.message : String(error) });
  };
  const send = (id: string, credential: Record<string, unknown>) => {
    props.onTry();
    signIn.mutate({ id, credential }, { onError: refused, onSettled: () => setRound((n) => n + 1) });
  };
  // The name field's offer: one challenge, waiting while the page is open
  // (the browser shows it as the field is focused), dropped for the button.
  const { offering } = props;
  useEffect(() => {
    if (!offering) return;
    const stop = new AbortController();
    autofill.current = stop;
    void (async () => {
      if (!(await autofillOffered()) || stop.signal.aborted) return;
      const challenge = await call(api.POST("/api/v1/auth/passkey/challenge"));
      if (stop.signal.aborted) return;
      const credential = await askPasskey(challenge.options, { conditional: true, signal: stop.signal });
      send(challenge.id, credential);
    })().catch(() => {
      // Stopped for the button, or the page left: nothing to say.
    });
    // The server's challenge lasts five minutes: a new one before then.
    renew.current = setTimeout(() => setRound((n) => n + 1), AUTOFILL_RENEWED_MS);
    return () => {
      clearTimeout(renew.current);
      stop.abort();
    };
    // Again after each try.
  }, [offering, round]);
  const start = async () => {
    if (waiting || signIn.isPending) return;
    // The button's own request instead, renewed by nothing meanwhile.
    clearTimeout(renew.current);
    autofill.current?.abort();
    const signal = browser.open();
    setSaid(null);
    setWaiting(true);
    try {
      const challenge = await call(api.POST("/api/v1/auth/passkey/challenge"));
      const credential = await askPasskey(challenge.options, { signal });
      send(challenge.id, credential);
    } catch (error) {
      // The page left meanwhile: nothing to say.
      if (signal.aborted) return;
      refused(error);
      setRound((n) => n + 1);
    } finally {
      if (!signal.aborted) setWaiting(false);
    }
  };
  return {
    start: () => void start(),
    busy: waiting || signIn.isPending,
    said,
    clear: () => setSaid(null),
    failed: signIn.error instanceof Failure ? signIn.error : null,
  };
}

/** Sign in with a passkey: secondary, full width, the key's icon. */
export function PasskeyButton(props: { busy: boolean; onClick: () => void }) {
  const { t } = useTranslation("signin");
  return (
    <button
      type="button"
      className={cx(way, "cursor-pointer")}
      aria-disabled={props.busy || undefined}
      aria-busy={props.busy || undefined}
      onClick={() => !props.busy && props.onClick()}
    >
      {props.busy ? <Spinner /> : <Icon name="passkey" className="size-[18px]" />}
      {props.busy ? t("passkeys.waiting") : t("passkeys.signIn")}
    </button>
  );
}
