// Setting the provider up, or changing it (DESIGN.md#single-sign-on): what
// to give the provider, what to take from it, and its button's name.
// Check and save asks the issuer before saving; a new issuer is another
// provider, so the accounts linked now are unlinked once the owner agrees,
// asked only when the server has found nothing else wrong with the form.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { Link, Navigate, useNavigate } from "react-router";
import { api, Failure, type Me } from "../api";
import { andList } from "../format";
import { aboutFields, AreaHead, asError, callWithReason, fieldError, reasonOf, useSay } from "../settings/common";
import { focusFirst } from "../setup/FirstAccount";
import { AskFirst, Button, buttonClass, Field, Problem, Skeleton } from "../ui";
import { isOwner } from "../users/data";
import { providerChanged, providerPath, providerQuery, trimSlash, type Provider } from "./data";
import { ButtonPicture } from "./parts";

const PAGE = "/settings/users/sign-in";
const CALLBACK = "/api/v1/auth/sso/callback";

/** The redirect address the provider is given, made from this server's address. */
export function redirectFor(address: string): string {
  return `${trimSlash(address)}${CALLBACK}`;
}

export function ProviderPage({ me }: { me: Me }) {
  const { t } = useTranslation("users");
  const provider = useQuery(providerQuery);
  // Set by the server's environment, it's changed there.
  if (!isOwner(me) || provider.data?.set_by) return <Navigate to={PAGE} replace />;
  const title = provider.data ? t("signIn.form.changeTitle") : t("signIn.form.setUpTitle");
  return (
    <div className="flex flex-col gap-section">
      <AreaHead area="users" guide="sign-in" title={title} back={{ to: PAGE, label: t("tabs.signIn") }} />
      {provider.isPending && <Skeleton className="h-96 w-full max-w-[44rem]" />}
      {provider.error && <Problem error={provider.error} retry={() => void provider.refetch()} />}
      {provider.data !== undefined && <ProviderForm saved={provider.data} />}
    </div>
  );
}

type Draft = { address: string; issuer: string; client: string; secret: string; name: string };

function ProviderForm({ saved }: { saved: Provider | null }) {
  const { t } = useTranslation(["users", "signin"]);
  const client = useQueryClient();
  const navigate = useNavigate();
  const say = useSay();
  const fresh = saved === null;
  const [draft, setDraft] = useState<Draft>(() => ({
    // The provider's saved address; else the one this browser opened Bosh at.
    address: saved?.address ?? window.location.origin,
    issuer: saved?.issuer ?? "",
    client: saved?.client_id ?? "",
    secret: "",
    name: saved?.name ?? "",
  }));
  // The question, and which provider it's about replacing.
  const [asking, setAsking] = useState<{ provider?: string; linked: number; without: string[] } | null>(null);
  const [copied, setCopied] = useState(false);
  const set = (change: Partial<Draft>) => setDraft((d) => ({ ...d, ...change }));
  const linked = saved?.linked ?? 0;
  // Leaving stops the check on its way, and one still waiting for the network: nothing is saved,
  // unless the server just had.
  const leaving = useRef<AbortSignal>(undefined);
  useEffect(() => {
    const here = new AbortController();
    leaving.current = here.signal;
    return () => here.abort();
  }, []);
  const left = () => leaving.current?.aborted;
  const save = useMutation({
    mutationFn: (unlink: boolean) =>
      callWithReason(
        api.PUT("/api/v1/sign-in/providers/{kind}", {
          ...providerPath,
          signal: leaving.current,
          body: {
            name: draft.name.trim(),
            address: draft.address.trim(),
            issuer: draft.issuer.trim(),
            client_id: draft.client.trim(),
            client_secret: draft.secret.trim() || null,
            unlink,
          },
        }),
      ),
    onSuccess: (answer) => {
      setAsking(null);
      providerChanged(client, answer);
      void client.invalidateQueries({ queryKey: ["accounts"] });
      if (left()) return void client.invalidateQueries({ queryKey: ["sso"] });
      // Agreed to, and another provider now: the accounts linked to the old one were unlinked.
      const flash =
        asking && answer.id !== asking.provider
          ? t("signIn.form.savedIssuer")
          : fresh
            ? t("signIn.form.savedFresh", { name: answer.name })
            : t("signIn.form.saved");
      say(flash);
      navigate(PAGE, { state: { flash } });
    },
    onError: (error) => {
      if (left()) {
        // Whether it was saved isn't known: where the person went shows what the server has.
        void client.invalidateQueries({ queryKey: ["sso"] });
        void client.invalidateQueries({ queryKey: ["accounts"] });
        return;
      }
      if (reasonOf(error) !== "issuer_change") {
        setAsking(null);
        return;
      }
      const details =
        error instanceof Failure ? (error.details as { linked?: number; without_password?: string[] }) : {};
      setAsking({
        provider: saved?.id,
        linked: details.linked ?? linked,
        without: details.without_password ?? [],
      });
    },
  });
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (!save.isPending) save.mutate(false);
  };
  // Refused, the question closed if it was open: to the first field in error.
  const form = useRef<HTMLFormElement>(null);
  useEffect(() => {
    if (save.error) focusFirst(form.current);
  }, [save.error]);
  const copy = () => {
    void navigator.clipboard?.writeText(redirectFor(draft.address)).then(() => setCopied(true));
  };
  const issuerError = fieldError(save.error, "issuer");
  const secretError = fieldError(save.error, "secret") ?? fieldError(save.error, "client_secret");
  const where = fresh ? t("signIn.form.yourProvider") : saved.name;
  const without = saved?.without_password ?? [];
  // Changing it unlinks: said only when someone is linked.
  const issuerHint =
    fresh || linked === 0
      ? t("signIn.form.issuerHint")
      : `${t("signIn.form.issuerHint")} ${t("signIn.form.issuerChangeHint", { count: linked })}${
          without.length ? t("signIn.form.issuerChangeStuck", { names: andList(without), count: without.length }) : ""
        }.`;
  const shownName = draft.name.trim() || t("signIn.form.yourProvider");
  const reasonShown =
    save.error && reasonOf(save.error) !== "issuer_change" && !aboutFields(save.error) ? asError(save.error) : null;
  return (
    <>
      <form ref={form} noValidate onSubmit={submit} className="bar-room flex max-w-[44rem] flex-col gap-section">
        <Step legend={t("signIn.form.at", { where })}>
          <p className="text-base text-ink-soft">{t("signIn.form.atLine")}</p>
          <Field
            label={t("signIn.form.address")}
            className="[&_input]:font-mono"
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            inputMode="url"
            value={draft.address}
            readOnly={save.isPending}
            hint={t("signIn.form.addressHint")}
            error={fieldError(save.error, "address")}
            onChange={(event) => {
              set({ address: event.target.value });
              setCopied(false);
            }}
          />
          <Field label={t("signIn.form.redirect")} readOnly value={redirectFor(draft.address)}>
            {(control) => (
              <span className="flex gap-2">
                <input
                  {...control}
                  readOnly
                  value={redirectFor(draft.address)}
                  className={`${control.className} font-mono`}
                  onFocus={(event) => event.currentTarget.select()}
                />
                <Button kind="secondary" icon="copy" onClick={copy}>
                  {t("signIn.form.copy")}
                </Button>
              </span>
            )}
          </Field>
          <p role="status" className="-mt-3 min-h-5 text-sm text-muted">
            {copied ? t("signIn.form.copied") : ""}
          </p>
        </Step>
        <Step legend={t("signIn.form.from", { where })}>
          <Field
            label={t("signIn.form.issuer")}
            className="[&_input]:font-mono"
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            inputMode="url"
            value={draft.issuer}
            readOnly={save.isPending}
            hint={issuerHint}
            error={issuerError}
            onChange={(event) => set({ issuer: event.target.value })}
          />
          <Field
            label={t("signIn.form.client")}
            className="[&_input]:font-mono"
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            value={draft.client}
            readOnly={save.isPending}
            error={fieldError(save.error, "client_id")}
            onChange={(event) => set({ client: event.target.value })}
          />
          <Field
            label={fresh ? t("signIn.form.secret") : t("signIn.form.newSecret")}
            required={fresh}
            type="password"
            className="[&_input]:font-mono"
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            value={draft.secret}
            readOnly={save.isPending}
            hint={fresh ? undefined : t("signIn.form.secretHint")}
            error={secretError}
            onChange={(event) => set({ secret: event.target.value })}
          />
        </Step>
        <Step legend={t("signIn.form.onPage")}>
          <Field
            label={t("signIn.form.name")}
            autoComplete="off"
            placeholder={t("signIn.form.namePlaceholder")}
            value={draft.name}
            readOnly={save.isPending}
            error={fieldError(save.error, "name")}
            hint={
              <span className="inline-flex flex-wrap items-center gap-2">
                {t("signIn.form.nameHint")}
                <ButtonPicture name={shownName} dashed />
                <span className="sr-only">{t("signin:sso.signInWith", { name: shownName })}</span>
              </span>
            }
            onChange={(event) => set({ name: event.target.value })}
          />
        </Step>
        {reasonShown && <Problem error={reasonShown} />}
        <div className="flex flex-wrap gap-3">
          {/* Focus stays on it while it checks, for the question to give back. */}
          <Button
            type="submit"
            kind="primary"
            busy={save.isPending && !asking && t("signIn.checking")}
            aria-disabled={save.isPending || undefined}
          >
            {t("signIn.form.checkAndSave")}
          </Button>
          <Link to={PAGE} className={buttonClass("quiet")}>
            {t("cancel")}
          </Link>
        </div>
      </form>
      {asking && (
        <AskFirst
          title={t("signIn.form.issuerTitle")}
          confirm={t("signIn.form.issuerConfirm")}
          busy={save.isPending && t("signIn.checking")}
          onConfirm={() => save.mutate(true)}
          onCancel={() => setAsking(null)}
        >
          <p>{t("signIn.form.issuerLine", { count: asking.linked })}</p>
          {asking.without.length > 0 && (
            <p>
              <strong>
                {t("signIn.noPasswordNames", { names: andList(asking.without), count: asking.without.length })}
              </strong>
              {t("signIn.form.issuerStuck", { count: asking.without.length })}
            </p>
          )}
        </AskFirst>
      )}
    </>
  );
}

function Step({ legend, children }: { legend: string; children: ReactNode }) {
  return (
    <fieldset className="flex min-w-0 flex-col gap-5">
      <legend className="mb-4 font-display text-subheading">{legend}</legend>
      {children}
    </fieldset>
  );
}
