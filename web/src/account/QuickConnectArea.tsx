// Account → Quick Connect (specs/web.md#signing-in, specs/jellyfin.md#quick-connect,
// mockups/web/account.js): a Jellyfin app shows a code; the person types it,
// checks which app and device asked and from where, and approves it as one
// of the account's profiles, with that profile's PIN where switching to it
// would ask. Every profile has it. The danger is being talked into
// approving someone else's code, so the warning comes first, and a request
// from away says so before Approve.
import { AddressOffer } from "../address/Offer";
import { useMutation, useQuery } from "@tanstack/react-query";
import { useCallback, useEffect, useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { useSearchParams } from "react-router";
import { api, call, Failure, isAdmin, type Me, tryAgainIn } from "../api";
import { when } from "../format";
import { PlaceLine, PlacesCredit } from "../places";
import type { components } from "../schema";
import { asError } from "../settings/common";
import { Face } from "../signin/Face";
import { Button, cx, Field, Icon, Notice, Problem, Skeleton, useUntil } from "../ui";
import { picksQuery, type Pick } from "./data";
import { AccountHead } from "./parts";
import { Addresses } from "../address/Addresses";
import { useAddresses } from "../address/data";
import { codeFrom, takeCode } from "./quickConnectLink";

type Waiting = components["schemas"]["QuickConnectRequestView"];

type Stage =
  | { kind: "enter" }
  | { kind: "check"; code: string; request: Waiting; endsAt: number }
  | { kind: "done"; request: Waiting; as: string }
  | { kind: "undone"; request: Waiting };

/** "482913" as people read it: "482 913". */
function spaced(code: string): string {
  return code.length > 3 ? `${code.slice(0, 3)} ${code.slice(3)}` : code;
}

/** The digits typed, at most six. */
function digits(typed: string): string {
  return typed.replace(/\D/g, "").slice(0, 6);
}

/** The icon for a device, by what the app calls it; a TV's when it's unclear. */
function deviceIcon(device: string): "phone" | "computer" | "tv" {
  if (/iphone|ipad|phone|pixel|galaxy|android(?!.*tv)/i.test(device)) return "phone";
  if (/mac|windows|\bpc\b|laptop|linux/i.test(device)) return "computer";
  return "tv";
}

/** Until when approving is locked, from a refusal that says so. */
function lockedUntil(error: unknown): number | null {
  return error instanceof Failure && error.reason === "quick_connect_locked"
    ? Date.now() + (error.retryAfter ?? 600) * 1000
    : null;
}

function isOff(error: unknown): boolean {
  return error instanceof Failure && error.reason === "quick_connect_off";
}

function isNotWaiting(error: unknown): boolean {
  return error instanceof Failure && error.reason === "code_not_waiting";
}

/** The time now, kept current every `every` ms while `running`, so what's counted down from it moves. */
function useNow(running: boolean, every: number): number {
  const [now, setNow] = useState(() => Date.now());
  useEffect(() => {
    if (!running) return;
    setNow(Date.now());
    const timer = window.setInterval(() => setNow(Date.now()), every);
    return () => window.clearInterval(timer);
  }, [running, every]);
  return now;
}

export function QuickConnectArea({ me }: { me: Me }) {
  const { t } = useTranslation("account");
  const [params] = useSearchParams();
  // An address with the code (`/quick-connect/482913`) fills it in; looking it up stays the person's step.
  // The code kept through signing in is taken either way, so it's never filled in again later.
  const [code, setCode] = useState(() => {
    const kept = takeCode();
    return codeFrom(params.get("code")) ?? kept ?? "";
  });
  const [stage, setStage] = useState<Stage>({ kind: "enter" });
  const [locked, setLocked] = useState<number | null>(null);
  const [off, setOff] = useState(false);
  const [codeError, setCodeError] = useState<string | null>(null);
  const heading = useRef<HTMLHeadingElement>(null);
  // While locked, the countdown moves, and the lock lifts on its own when it ends.
  const now = useNow(locked !== null, 15_000);
  useUntil(locked, () => setLocked(null));
  const lookup = useMutation({
    mutationFn: (typed: string) => call(api.POST("/api/v1/quick-connect/lookup", { body: { code: typed } })),
    // When it ends, by this browser's clock: from the seconds the server says are left, as the clocks may differ.
    onSuccess: (request, typed) =>
      setStage({ kind: "check", code: typed, request, endsAt: Date.now() + request.ends_in * 1000 }),
    onError: (error) => {
      const until = lockedUntil(error);
      if (until) return setLocked(until);
      if (isOff(error)) return setOff(true);
      if (isNotWaiting(error)) return setCodeError(t("quickConnect.notWaiting"));
      setCodeError(null);
    },
  });
  // A new stage brings its heading into focus, so it's heard.
  useEffect(() => {
    if (stage.kind !== "enter") heading.current?.focus();
  }, [stage.kind]);
  const resetLookup = lookup.reset;
  const back = useCallback(
    (error?: string) => {
      setStage({ kind: "enter" });
      setCode("");
      setCodeError(error ?? null);
      resetLookup();
    },
    [resetLookup],
  );
  const gone = useCallback(() => back(t("quickConnect.gone")), [back, t]);
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (locked && locked > Date.now()) return;
    setLocked(null);
    if (code.length !== 6) return setCodeError(t("quickConnect.sixDigits"));
    setCodeError(null);
    lookup.mutate(code);
  };
  const head = <AccountHead title={t("areas.quick-connect.name")} line={t("quickConnect.line")} />;
  if (off) {
    return (
      <div className="flex flex-col gap-6">
        {head}
        <Notice tone="trouble" icon="lock" title={t("quickConnect.offTitle")} className="max-w-[44rem]">
          {!isAdmin(me) ? t("quickConnect.offAsk") : t("quickConnect.offAdmin")}
        </Notice>
      </div>
    );
  }
  if (stage.kind === "done") {
    return (
      <div className="flex flex-col gap-6">
        {head}
        <AddressOffer me={me} occasion="quick" />
        <Done
          me={me}
          request={stage.request}
          as={stage.as}
          onAnother={() => back()}
          onUndone={() => setStage({ kind: "undone", request: stage.request })}
        />
      </div>
    );
  }
  if (stage.kind === "undone") {
    const { request } = stage;
    return (
      <div className="flex flex-col gap-6">
        {head}
        <div role="status" className="max-w-[44rem]">
          <Notice
            tone="trouble"
            icon="undo"
            live={false}
            title={t("quickConnect.undoneTitle", {
              app: request.app || t("quickConnect.anApp"),
              device: request.device || t("quickConnect.aDevice"),
            })}
            action={<Button onClick={() => back()}>{t("quickConnect.another")}</Button>}
          />
        </div>
      </div>
    );
  }
  if (stage.kind === "check") {
    return (
      <div className="flex flex-col gap-6">
        {head}
        <Check
          me={me}
          code={stage.code}
          request={stage.request}
          endsAt={stage.endsAt}
          headingRef={heading}
          onBack={() => back()}
          onGone={gone}
          onLocked={(until) => {
            setLocked(until);
            back();
          }}
          onOff={() => setOff(true)}
          onDone={(as) => setStage({ kind: "done", request: stage.request, as })}
        />
      </div>
    );
  }
  // Just locked, `now` hasn't caught up yet: the time left counts from now itself.
  const current = locked !== null ? Math.max(now, Date.now()) : now;
  const isLocked = locked !== null && locked > current;
  const other = lookup.error && !lockedUntil(lookup.error) && !isOff(lookup.error) && !isNotWaiting(lookup.error);
  return (
    <div className="flex flex-col gap-6">
      {head}
      {isLocked ? (
        <Notice tone="problem" alert title={t("quickConnect.lockedTitle")} className="max-w-[44rem]">
          <p className="text-pretty">{`${tryAgainIn(Math.max(1, Math.ceil((locked - current) / 1000)))} ${t("quickConnect.lockedLine")}`}</p>
        </Notice>
      ) : (
        <Notice
          tone="trouble"
          icon="shield"
          live={false}
          title={t("quickConnect.warnTitle")}
          className="max-w-[44rem] bg-caution-soft [&>svg]:text-caution"
        >
          <p className="text-pretty">{t("quickConnect.warn")}</p>
        </Notice>
      )}
      <form noValidate onSubmit={submit} className="flex flex-col items-start gap-4">
        <Field
          label={t("quickConnect.codeLabel")}
          hint={codeError ? undefined : t("quickConnect.codeHint")}
          error={codeError ?? undefined}
          name="code"
          inputMode="numeric"
          autoComplete="one-time-code"
          placeholder="000 000"
          maxLength={7}
          readOnly={isLocked}
          value={isLocked ? "" : spaced(code)}
          onChange={(event) => setCode(digits(event.target.value))}
          className="[&_input]:h-16 [&_input]:w-[11ch] [&_input]:px-4 [&_input]:font-mono [&_input]:text-[32px]! [&_input]:tracking-[0.12em] [&_input]:tabular-nums [&_input]:placeholder:text-muted [&_input]:read-only:bg-well"
        />
        {!isLocked && (
          <Button type="submit" kind="primary" busy={lookup.isPending && t("quickConnect.lookingUp")}>
            {t("quickConnect.continue")}
          </Button>
        )}
        {other && <Problem error={asError(lookup.error)} />}
      </form>
      <AddingToApp />
    </div>
  );
}

/** Where an app finds Bosh: Bosh's address, and the one on this network for a TV at home. */
function AddingToApp() {
  const { t } = useTranslation("account");
  const { main, local } = useAddresses();
  if (!main && !local) return null;
  return (
    <section aria-labelledby="qc-where" className="flex max-w-[44rem] flex-col gap-2 border-t border-line pt-6">
      <h2 id="qc-where" className="font-display text-subheading">
        {t("quickConnect.addingTitle")}
      </h2>
      <p className="text-sm text-ink-soft">{t("quickConnect.addingLine")}</p>
      <Addresses />
    </section>
  );
}

/** Approved: who the app signs in as, with Undo straight after, before or after the app signs in. */
function Done(props: { me: Me; request: Waiting; as: string; onAnother: () => void; onUndone: () => void }) {
  const { t } = useTranslation("account");
  const { request } = props;
  const undo = useMutation({
    mutationFn: () => call(api.POST("/api/v1/quick-connect/undo", { body: { request: request.id } })),
    onSuccess: props.onUndone,
  });
  return (
    <div role="status" className="flex max-w-[44rem] flex-col gap-4">
      <Notice
        tone="good"
        live={false}
        title={t("quickConnect.doneTitle", {
          app: request.app || t("quickConnect.anApp"),
          device: request.device || t("quickConnect.aDevice"),
          name: props.as,
        })}
        action={
          <div className="flex flex-wrap gap-3">
            <Button onClick={props.onAnother} disabled={undo.isPending}>
              {t("quickConnect.another")}
            </Button>
            <Button kind="quiet" onClick={() => undo.mutate()} busy={undo.isPending && t("quickConnect.undoing")}>
              {t("quickConnect.undo")}
            </Button>
          </div>
        }
      >
        <p className="text-pretty">
          {props.me.profile.main ? t("quickConnect.doneLine") : t("quickConnect.doneLineMain")}
        </p>
      </Notice>
      {undo.error && <Problem error={asError(undo.error)} />}
    </div>
  );
}

/** The app that asked, who it signs in as, and Approve. */
function Check(props: {
  me: Me;
  code: string;
  request: Waiting;
  endsAt: number;
  headingRef: React.RefObject<HTMLHeadingElement | null>;
  onBack: () => void;
  onGone: () => void;
  onLocked: (until: number) => void;
  onOff: () => void;
  onDone: (as: string) => void;
}) {
  const { t } = useTranslation("account");
  const { request } = props;
  // The page's own word for where it asked from: a private network that
  // isn't the home's, or a country, is away (places.tsx).
  const place = request.place ?? { kind: request.home_network ? "home" : "none" };
  const home = place.kind === "home";
  const picks = useQuery(picksQuery);
  const [chosen, setChosen] = useState<string>(props.me.profile.id);
  const [pin, setPin] = useState("");
  const [pinError, setPinError] = useState<string | null>(null);
  const headingId = useId();
  const pick = picks.data?.find((p) => p.id === chosen);
  const approve = useMutation({
    mutationFn: () =>
      call(
        api.POST("/api/v1/quick-connect/approve", {
          body: { request: request.id, code: props.code, profile: chosen, pin: pick?.pin_needed ? pin : undefined },
        }),
      ),
    onSuccess: (answer) => props.onDone(answer.profile.name),
    onError: (error) => {
      const until = lockedUntil(error);
      if (until) return props.onLocked(until);
      if (isOff(error)) return props.onOff();
      if (!(error instanceof Failure)) return;
      const name = pick?.name ?? "";
      if (isNotWaiting(error)) return props.onGone();
      if (error.code === "wrong_pin") return setPinError(t("quickConnect.wrongPin", { name }));
      if (error.code === "pin_needed") {
        void picks.refetch();
        return setPinError(t("quickConnect.pinNeeded", { name }));
      }
      if (error.code === "pin_locked") return setPinError(t("quickConnect.pinStopped", { name }));
      if (error.status === 429)
        return setPinError(`${t("quickConnect.pinResting", { name })} ${tryAgainIn(error.retryAfter ?? 900)}`);
    },
  });
  const submit = (event: FormEvent<HTMLFormElement>) => {
    event.preventDefault();
    if (pick?.pin_needed && pin.length < 4) return setPinError(t("quickConnect.typePin", { name: pick.name }));
    setPinError(null);
    approve.mutate();
  };
  const app = request.app || t("quickConnect.anApp");
  const device = request.device || t("quickConnect.aDevice");
  // The time left moves; when the code ends, it's gone, and Approve with
  // it, unless an approval is already on its way (the server says then).
  const now = useNow(true, 15_000);
  const minutes = Math.max(1, Math.ceil((props.endsAt - now) / 60_000));
  const { endsAt, onGone } = props;
  const approving = approve.isPending;
  useUntil(approving ? null : endsAt, onGone);
  const shownError =
    approve.error &&
    approve.error instanceof Failure &&
    !pinError &&
    !lockedUntil(approve.error) &&
    !isOff(approve.error) &&
    !isNotWaiting(approve.error)
      ? approve.error
      : null;
  // A div as a region: the page frame takes the top padding off its first
  // section, which is meant for plain sections, not this card.
  return (
    <div
      role="region"
      aria-labelledby={headingId}
      className="flex max-w-[44rem] flex-col rounded-lg border border-line bg-raised p-6 max-sm:rounded-md max-sm:p-4"
    >
      <div className="flex items-center gap-3.5">
        <span
          className="grid size-12 shrink-0 place-items-center rounded-md bg-tint-soft text-primary-strong"
          aria-hidden="true"
        >
          <Icon name={deviceIcon(request.device)} className="size-6" />
        </span>
        <div className="flex min-w-0 flex-col gap-0.5">
          <h2
            id={headingId}
            ref={props.headingRef}
            tabIndex={-1}
            className="text-subheading font-semibold focus:outline-none"
          >
            {app} {request.version && <span className="text-base font-normal text-muted">{request.version}</span>}
          </h2>
          <p className="text-md text-ink-soft">{t("quickConnect.saysOn", { device })}</p>
        </div>
      </div>
      <dl className="mt-5 grid grid-cols-[auto_1fr] gap-x-5 gap-y-2 border-t border-line pt-4 text-base max-sm:grid-cols-1 max-sm:gap-y-0.5">
        <dt className="text-muted">{t("quickConnect.from")}</dt>
        <dd className="flex flex-wrap items-center gap-x-1.5 max-sm:mb-2">
          <Icon name={home ? "home" : "pin"} className="size-[18px] text-ink-soft" />
          <span>
            <PlaceLine place={place} address={request.address} home={t("quickConnect.homeNetwork")} strong />
          </span>
        </dd>
        <dt className="text-muted">{t("quickConnect.asked")}</dt>
        <dd className="max-sm:mb-2">{when(request.created)}</dd>
        <dt className="text-muted">{t("quickConnect.code")}</dt>
        <dd>
          <span className="font-mono tracking-[0.08em] tabular-nums">{spaced(props.code)}</span>
          {` · ${t("quickConnect.endsIn", { count: minutes })}`}
        </dd>
      </dl>
      {!home && (
        <Notice tone="caution" live={false} title={t("quickConnect.awayTitle")} className="mt-4">
          <p className="text-pretty">{t("quickConnect.awayLine")}</p>
        </Notice>
      )}
      <form noValidate onSubmit={submit} className="mt-5 flex flex-col border-t border-line pt-5">
        <fieldset className="flex min-w-0 flex-col gap-1">
          <legend className="mb-2 text-sm font-semibold text-ink-soft">{t("quickConnect.signInAs")}</legend>
          {picks.isPending && <Skeleton className="h-28 w-full" />}
          {picks.error && <Problem error={picks.error} retry={() => void picks.refetch()} />}
          {picks.data?.map((p) => (
            <ProfileChoice
              key={p.id}
              pick={p}
              checked={p.id === chosen}
              onChoose={() => {
                setChosen(p.id);
                setPin("");
                setPinError(null);
              }}
            />
          ))}
        </fieldset>
        {pick?.pin_needed && (
          <Field
            label={t("quickConnect.pinLabel", { name: pick.name })}
            type="password"
            inputMode="numeric"
            autoComplete="off"
            maxLength={6}
            value={pin}
            error={pinError ?? undefined}
            onChange={(event) => setPin(digits(event.target.value))}
            className="mt-4 max-w-56 [&_input]:font-mono [&_input]:tracking-[0.2em]"
          />
        )}
        {!pick?.pin_needed && pinError && (
          <p role="alert" className="mt-4 text-sm text-danger">
            {pinError}
          </p>
        )}
        <Notice
          tone="trouble"
          icon="shield"
          live={false}
          title={t("quickConnect.finalTitle")}
          className="mt-5 mb-4 bg-caution-soft [&>svg]:text-caution"
        >
          <p className="text-pretty">{t("quickConnect.final", { name: pick?.name ?? "" })}</p>
        </Notice>
        <div className="flex flex-wrap gap-3 max-sm:[&>button]:flex-[1_1_100%]">
          <Button type="submit" kind="primary" busy={approve.isPending && t("quickConnect.approving")} disabled={!pick}>
            {t("quickConnect.approveAs", { name: pick?.name ?? "" })}
          </Button>
          <Button kind="quiet" onClick={props.onBack} disabled={approve.isPending}>
            {t("quickConnect.notThis")}
          </Button>
        </div>
        {shownError && <Problem error={shownError} className="mt-4" />}
      </form>
      <PlacesCredit places={[place]} className="mt-5" />
    </div>
  );
}

function ProfileChoice({ pick, checked, onChoose }: { pick: Pick; checked: boolean; onChoose: () => void }) {
  const { t } = useTranslation("account");
  return (
    <label
      className={cx(
        "flex min-h-14 cursor-pointer items-center gap-3 rounded-md py-1.5 pr-3 pl-2",
        "has-[:focus-visible]:outline-3 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-focus",
        checked ? "bg-tint shadow-[inset_0_0_0_1.5px_var(--color-primary-strong)]" : "hover:bg-well",
      )}
    >
      <input
        type="radio"
        name="quick-connect-profile"
        checked={checked}
        onChange={onChoose}
        className="size-[18px] shrink-0 accent-primary"
      />
      <Face id={pick.id} name={pick.name} picture={pick.picture} className="size-11 text-[19px]" />
      <span className="flex min-w-0 flex-col gap-0.5">
        <strong className="font-semibold">{pick.name}</strong>
        {pick.current ? (
          <small className="text-sm text-muted">{t("quickConnect.you")}</small>
        ) : (
          pick.pin_needed && (
            <small className="inline-flex items-center gap-1 text-sm text-muted">
              <Icon name="lock" className="size-3.5" />
              {t("quickConnect.asksPin", { name: pick.name })}
            </small>
          )
        )}
      </span>
    </label>
  );
}
