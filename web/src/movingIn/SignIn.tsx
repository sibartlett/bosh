// Signing in with Plex and choosing the server (specs/moving-in.md#the-steps,
// DESIGN.md#moving-in): Plex's PIN flow in a window of its own, which this
// page waits on; or an address and a token, which are never kept; then
// the account's servers, only its own choosable. Settings → Moving in and
// setup's Your Plex server both use these.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import { fieldError } from "../settings/common";
import {
  asError,
  Badge,
  Button,
  cx,
  Field,
  Icon,
  Notice,
  Problem,
  Skeleton,
  Spinner,
  useErrorFocus,
  useSent,
} from "../ui";
import {
  askTheMoveAgain,
  choicesFor,
  codeOf,
  planQuery,
  serversQuery,
  signInEvery,
  signInQuery,
  type ServerInfo,
  type SignInState,
} from "./data";

/** Plex's sign-in page, once asked for: opened again from here. */
let signInPage: string | null = null;

/** Forgets Plex's sign-in page: for tests. */
export function forgetSignInPage() {
  signInPage = null;
}

/**
 * Starts Plex's PIN flow from a click: a window opened at once (later, a
 * browser would block it), then sent to Plex's page once the server gives
 * it. Resolves once it's asked for; the page then waits for Plex's yes.
 */
export async function startPlexSignIn(): Promise<void> {
  const window_ = globalThis.open?.("", "bosh-plex-sign-in", "popup,width=640,height=760") ?? null;
  try {
    const started = await call(api.POST("/api/v1/moving-in/plex/sign-in"));
    if (!("url" in started)) return;
    signInPage = started.url;
    if (window_) window_.location.href = started.url;
  } catch (error) {
    window_?.close();
    throw error;
  }
}

/** Plex's window, waited on: it goes on by itself once Plex says yes. */
export function PlexWaiting(props: {
  onSignedIn: (state: SignInState) => void;
  onCancel: () => void;
  tokenLink: ReactNode;
  /** Signing in for a move there already is: the choices made for another stay as they are. */
  keepChoices?: boolean;
  className?: string;
}) {
  const { t } = useTranslation("movingIn");
  const sign = useQuery({ ...signInQuery, refetchInterval: signInEvery });
  const [asking, setAsking] = useState<unknown>(null);
  const [reopened, setReopened] = useState(false);
  const client = useQueryClient();
  const done = useRef(false);
  // Only an answer since this began counts: a sign-in before holds until
  // Plex allows the new one (`waiting`), and the cache may still have it.
  const [since] = useState(() => Date.now());
  const { onSignedIn, keepChoices } = props;
  useEffect(() => {
    if (sign.data?.signed_in && !sign.data.waiting && sign.dataUpdatedAt > since && !done.current) {
      done.current = true;
      if (sign.data.server && !keepChoices) choicesFor(sign.data.server.id);
      // Of the sign-in before: this one may not have that server.
      void client.resetQueries({ queryKey: planQuery.queryKey });
      void client.resetQueries({ queryKey: serversQuery.queryKey });
      askTheMoveAgain(client);
      onSignedIn(sign.data);
    }
  }, [sign.data, sign.dataUpdatedAt, since, onSignedIn, keepChoices, client]);
  const reopen = async () => {
    setAsking(null);
    if (signInPage) {
      globalThis.open?.(signInPage, "bosh-plex-sign-in", "popup,width=640,height=760");
    } else {
      try {
        await startPlexSignIn();
      } catch (error) {
        setAsking(error);
        return;
      }
    }
    setReopened(true);
  };
  const unreachable = codeOf(sign.error) === "plex_unreachable" || codeOf(asking) === "plex_unreachable";
  return (
    <div
      className={cx("flex max-w-[44rem] flex-col items-start gap-3 rounded-lg bg-sunken p-6", props.className)}
      role="status"
    >
      <span className="grid size-10 place-items-center rounded-full bg-tint-soft text-primary-soft">
        <Spinner />
      </span>
      <h2 className="font-display text-subheading">{t("signIn.allowTitle")}</h2>
      <p className="text-base text-ink-soft">{t("signIn.allowLine")}</p>
      {unreachable && (
        <Notice tone="trouble" icon="offline" title={t("signIn.plexAwayTitle")} live={false}>
          {t("signIn.plexAwayLine")}
        </Notice>
      )}
      {asking != null && !unreachable && (
        <Problem error={asking instanceof Error ? asking : new Error(String(asking))} />
      )}
      <div className="flex flex-wrap gap-3">
        <Button kind="secondary" icon="external" onClick={() => void reopen()}>
          {t("signIn.reopen")}
        </Button>
        <Button kind="quiet" onClick={props.onCancel}>
          {t("cancel")}
        </Button>
      </div>
      {reopened && <p className="sr-only">{t("signIn.reopened")}</p>}
      <p className="text-sm text-muted">{props.tokenLink}</p>
    </div>
  );
}

/** Signing in with a server's address and a Plex token, neither kept. */
export function TokenForm(props: {
  /** Signed in, with the form still open: where to go on to. */
  onSignedIn: (state: SignInState) => void;
  cancel: ReactNode;
  /** Signing in for a move there already is: the choices made for another stay as they are. */
  keepChoices?: boolean;
  submit?: string;
}) {
  const { t } = useTranslation("movingIn");
  const [address, setAddress] = useState("");
  const [token, setToken] = useState("");
  const [missing, setMissing] = useState<"address" | "token" | null>(null);
  const client = useQueryClient();
  const sent = useSent({ address, token });
  const send = useMutation({
    mutationFn: (body: { token: string; address: string }) =>
      call(api.POST("/api/v1/moving-in/plex/sign-in", { body })),
    onSuccess: (state) => {
      if (!("signed_in" in state)) return;
      client.setQueryData(signInQuery.queryKey, state);
      askTheMoveAgain(client);
      // Of the sign-in before: this account's may be others.
      void client.resetQueries({ queryKey: serversQuery.queryKey });
      if (!state.server) return;
      // They choose the server too: it's looked through anew, and its choices start over, though the form was left.
      if (!props.keepChoices) choicesFor(state.server.id);
      void client.resetQueries({ queryKey: planQuery.queryKey });
    },
  });
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const empty = !address.trim() ? "address" : !token.trim() ? "token" : null;
    setMissing(empty);
    if (empty) return toError();
    sent.send();
    const body = { token: token.trim(), address: address.trim() };
    send.mutate(body, {
      onSuccess: (state) => "signed_in" in state && props.onSignedIn(state),
    });
  };
  const [form, toError] = useErrorFocus(send);
  const error = send.error;
  const code = codeOf(error);
  const refused = {
    address: fieldError(error, "address"),
    token: code === "plex_refused" ? t("token.refused") : fieldError(error, "token"),
  };
  // One changed since it was sent isn't the one refused: the field isn't marked.
  const marked = {
    address: sent.changed("address") ? undefined : refused.address,
    token: sent.changed("token") ? undefined : refused.token,
  };
  // Said at the foot: a refusal of neither field, or of one changed since.
  const ofChanged = refused.address ?? refused.token;
  const atFoot =
    code === "plex_unreachable" || marked.address || marked.token ? null : ofChanged ? new Error(ofChanged) : error;
  const tokenError = missing === "token" ? t("token.tokenMissing") : marked.token;
  const addressError = missing === "address" ? t("token.addressMissing") : marked.address;
  return (
    <form ref={form} className="flex max-w-[34rem] flex-col gap-5" noValidate onSubmit={submit}>
      {code === "plex_unreachable" && (
        <Notice
          tone="trouble"
          icon="offline"
          title={t("token.unreachableTitle", { address: send.variables?.address ?? "" })}
        >
          {t("token.unreachableLine")}
        </Notice>
      )}
      <Field
        label={t("token.address")}
        name="address"
        value={address}
        onChange={(event) => {
          setAddress(event.target.value);
          if (refused.address) send.reset();
        }}
        className="[&_input]:font-mono"
        autoComplete="off"
        spellCheck={false}
        autoCapitalize="none"
        hint={t("token.addressHint")}
        error={addressError}
      />
      <Field
        label={t("token.token")}
        name="token"
        type="password"
        value={token}
        onChange={(event) => {
          setToken(event.target.value);
          if (refused.token) send.reset();
        }}
        className="[&_input]:font-mono"
        autoComplete="off"
        spellCheck={false}
        autoCapitalize="none"
        hint={t("token.tokenHint")}
        error={tokenError}
      />
      {atFoot != null && <Problem error={asError(atFoot)} />}
      <div className="flex flex-wrap items-center gap-3 border-t border-line pt-5 max-wide:flex-col-reverse max-wide:items-stretch">
        {props.cancel}
        <Button type="submit" kind="primary" busy={send.isPending && t("token.connecting")}>
          {props.submit ?? t("token.connect")}
        </Button>
      </div>
    </form>
  );
}

/** The account's Plex servers: its own choosable, shared ones not. */
export function ServerChoice(props: {
  account?: string | null;
  /** Chosen, with the form still open and no other picked since: where to go on to. */
  onChosen: () => void;
  /** Another is picked: they're still choosing. */
  onPick?: () => void;
  cancel: ReactNode;
  anotherAccount: () => void;
}) {
  const { t } = useTranslation("movingIn");
  const client = useQueryClient();
  const servers = useQuery(serversQuery);
  const owned = servers.data?.filter((s) => s.owned) ?? [];
  const [picked, setPicked] = useState<string | null>(null);
  // Typed for one that can't be reached: each its own, as nothing else sent says which it is.
  const [addresses, setAddresses] = useState<Record<string, string>>({});
  const [missing, setMissing] = useState(false);
  const chosenId = picked ?? owned[0]?.id ?? null;
  const chosen = owned.find((s) => s.id === chosenId);
  const address = (chosen && addresses[chosen.id]) ?? "";
  const sent = useSent({ server: chosenId ?? "", address });
  const choose = useMutation({
    mutationFn: (id: string | null) =>
      call(
        api.POST("/api/v1/moving-in/plex/server", {
          body: chosen && !chosen.reachable ? { address: address.trim() } : { id },
        }),
      ),
    // The server's as it's answered, though the form was left: it's looked through anew, and its choices start over.
    onSuccess: (server) => {
      choicesFor(server.id);
      void client.invalidateQueries({ queryKey: signInQuery.queryKey });
      void client.resetQueries({ queryKey: planQuery.queryKey });
    },
  });
  // Of the server it was sent for: not said of another picked since.
  const refused = choose.variables === chosenId ? choose.error : null;
  const pick = (id: string) => {
    setPicked(id);
    setMissing(false);
    props.onPick?.();
    if (choose.isError) choose.reset();
  };
  const [form, toError] = useErrorFocus(choose);
  if (servers.isPending) return <Skeleton className="h-40 w-full max-w-[44rem]" />;
  if (servers.error && !servers.data) return <Problem error={servers.error} retry={() => void servers.refetch()} />;
  const shared = servers.data!.filter((s) => !s.owned);
  if (owned.length === 0) {
    return (
      <section className="flex max-w-[44rem] flex-col items-start gap-3 rounded-lg bg-sunken p-6">
        <span className="grid size-10 place-items-center rounded-full bg-tint-soft text-primary-soft">
          <Icon name="key" className="size-5" />
        </span>
        <h2 className="font-display text-subheading">{t("server.noneTitle")}</h2>
        <p className="text-base text-ink-soft">{t("server.noneLine")}</p>
        <Button kind="primary" onClick={props.anotherAccount}>
          {t("server.anotherAccount")}
        </Button>
        {shared.length > 0 && (
          <ul className="mt-2 flex w-full flex-col gap-2" aria-label={t("server.sharedList")}>
            {shared.map((s) => (
              <li key={s.id}>
                <SharedServer server={s} />
              </li>
            ))}
          </ul>
        )}
      </section>
    );
  }
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    const empty = !!chosen && !chosen.reachable && !address.trim();
    setMissing(empty);
    if (empty) return toError();
    // Theirs now, whichever is first by the time it's answered.
    setPicked(chosenId);
    sent.send();
    choose.mutate(chosenId, {
      // Another picked while it connected: they go on with that one, once they continue with it.
      onSuccess: () => {
        if (!sent.changed("server")) props.onChosen();
      },
    });
  };
  const code = codeOf(refused);
  const addressRefused = fieldError(refused, "address");
  // One changed since it was sent isn't the one refused: why is said, and the field isn't marked.
  const addressMarked = sent.changed("address") ? undefined : addressRefused;
  return (
    <form ref={form} className="flex max-w-[44rem] flex-col gap-5" noValidate onSubmit={submit}>
      {props.account && (
        <p className="text-base text-ink-soft">
          <Trans
            t={t}
            i18nKey="server.signedInAs"
            values={{ account: props.account }}
            components={{ strong: <strong className="font-semibold text-ink" /> }}
          />
        </p>
      )}
      {code === "plex_unreachable" && (
        <Notice tone="trouble" icon="offline" title={t("server.unreachableTitle", { name: chosen?.name ?? "" })}>
          {t("server.unreachableLine")}
        </Notice>
      )}
      <fieldset className="flex flex-col gap-2">
        <legend className="sr-only">{t("server.legend")}</legend>
        {owned.map((s) => (
          <label
            key={s.id}
            className={cx(
              "flex cursor-pointer items-start gap-3 rounded-md border bg-raised px-4 py-3.5 text-base has-[:checked]:border-primary-soft has-[:checked]:shadow-[inset_0_0_0_1px_var(--color-primary-soft)] has-[:focus-visible]:outline-3 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-focus",
              "border-line-control",
            )}
          >
            <input
              type="radio"
              name="server"
              value={s.id}
              checked={s.id === chosenId}
              onChange={() => pick(s.id)}
              className="mt-1 size-[18px] shrink-0 accent-primary"
            />
            <span className="grid min-w-0 flex-1 gap-0.5">
              <strong className="font-semibold">{s.name}</strong>
              {s.version && <small className="text-sm text-muted">{t("server.version", { version: s.version })}</small>}
              {!s.reachable && (
                <small className="flex items-center gap-1.5 text-sm text-ink-soft">
                  <Icon name="offline" className="size-4" />
                  {t("server.away")}
                </small>
              )}
            </span>
            <Badge tone="tint-soft">{t("server.yours")}</Badge>
          </label>
        ))}
        {shared.map((s) => (
          <SharedServer key={s.id} server={s} />
        ))}
      </fieldset>
      {chosen && !chosen.reachable && (
        <Field
          label={t("server.addressOf", { name: chosen.name })}
          value={address}
          onChange={(event) => {
            setAddresses({ ...addresses, [chosen.id]: event.target.value });
            if (addressRefused) choose.reset();
          }}
          className="[&_input]:font-mono"
          placeholder="10.0.4.12:32400"
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="none"
          hint={t("server.addressHint")}
          error={missing ? t("server.addressMissing", { name: chosen.name }) : addressMarked}
        />
      )}
      {refused != null && code !== "plex_unreachable" && !addressMarked && <Problem error={asError(refused)} />}
      <div className="flex flex-wrap items-center gap-3 border-t border-line pt-5 max-wide:flex-col-reverse max-wide:items-stretch">
        {props.cancel}
        <Button type="submit" kind="primary" busy={choose.isPending && t("server.choosing")}>
          {t("server.look", { name: chosen?.name ?? "" })}
        </Button>
      </div>
    </form>
  );
}

function SharedServer({ server }: { server: ServerInfo }) {
  const { t } = useTranslation("movingIn");
  return (
    <div className="flex items-start gap-3 rounded-md border border-dashed border-line-control px-4 py-3.5 text-base text-ink-soft">
      <span className="grid min-w-0 flex-1 gap-0.5">
        <strong className="font-semibold">{server.name}</strong>
        <small className="text-sm text-muted">{t("server.sharedLine")}</small>
      </span>
      <Badge>{t("server.shared")}</Badge>
    </div>
  );
}
