// Settings → Network → Address (DESIGN.md#boshs-address; specs/remote.md#one-address):
// the one HTTPS address the household uses at home and away, how it's
// reached, and its two checks. From away: a phone on mobile data opens the
// check page by a QR code, or its typed code, and reports; when no phone gets
// through, the owner says what the phone showed and gets that failure's
// fixes. From home: this browser fetches the signed answer at Bosh's
// address, and the server says how it arrived. The owner alone changes the
// address, unless the server's environment sets it; other administrators
// read it and run the checks.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useEffect, useEffectEvent, useId, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Link } from "react-router";
import { api, call } from "../../api";
import { readPressed } from "../../queries";
import { forNow } from "../../askedAs";
import { andList, when } from "../../format";
import { t as translate } from "../../i18n";
import {
  AreaHead,
  asError,
  fieldError,
  LockedLine,
  SavedMark,
  Section,
  NOTE_LINK,
  TEXT_LINK,
  useHeadingFocus,
  useSay,
} from "../common";
import { placeIn, TrustNotice } from "../TrustNotice";
import { SetByEnvironment } from "../setBy";
import { areaName } from "../areas";
import { proxiesQuery, trustProxy } from "../proxies";
import {
  AskFirst,
  Badge,
  Button,
  Choice,
  cx,
  Field,
  Icon,
  mono,
  Notice,
  Problem,
  QrCode,
  Skeleton,
  Spinner,
  useErrorFocus,
  useUntil,
} from "../../ui";
import { Addresses } from "../../address/Addresses";
import {
  addressQuery,
  awayAsks,
  awayStanding,
  cantTell,
  GUIDES,
  guideUrl,
  onInternet,
  homeStanding,
  keepAddress,
  playsAway,
  reach,
  showing,
  WAYS,
  type AddressView,
  type AwayCheck,
  type HomeCheck,
  type SuggestedProxy,
  type Way,
} from "./data";
import { bare } from "../../address/data";
import { signInSettingsQuery } from "../../twoStep/data";

/** How long a check from away waits for a phone before it asks what the phone showed. */
const NO_SHOW_MS = 2 * 60_000;
/** How long a phone that started may take to report before Settings offers a new code. */
const STALLED_MS = 5 * 60_000;

/** When a check ran, as Settings says it: "today at 9:14 AM". */
const at = (ms: number) => when(new Date(ms).toISOString());

/** A name's host and its domain, for a DNS record: `bosh` and `example.com`. */
function split(name: string): { host: string; domain: string } {
  const host = name.split(":")[0] ?? name;
  const labels = host.split(".");
  return labels.length > 2 ? { host: labels[0]!, domain: labels.slice(1).join(".") } : { host: "@", domain: host };
}

/** The server's address on this network, without its scheme or port: `192.168.1.10`. */
const serverAt = (view: AddressView) => (view.local ? new URL(view.local).hostname : null);

/** Whether the server looks the name up: not a Tailscale one, which only the tailnet finds. */
const lookedUp = (view: AddressView) => view.way !== "home" && view.way !== "tailscale";

/** Leading elsewhere is only a caution: a proxy service may stand in front of Bosh. */
const healthTone = {
  found: "text-ink-soft",
  elsewhere: "text-caution",
  not_found: "text-danger",
  timeout: "text-danger",
};

export function AddressPage() {
  const { t } = useTranslation("settings");
  const address = useQuery({
    ...addressQuery,
    // While a phone may be checking, what it found comes in, and so does a name found at last. One leading
    // elsewhere may be as it should be for good, so it's asked about less.
    refetchInterval: ({ state: { data } }) => {
      if (data?.open) return 2000;
      if (!data || !lookedUp(data) || data.daily?.result === "found") return false;
      return data.daily?.result === "elsewhere" ? 5 * 60_000 : 30_000;
    },
  });
  return (
    <div className="flex flex-col gap-section" aria-busy={address.isPending || undefined}>
      <AreaHead
        area="network"
        guide="address"
        title={t("address.title")}
        back={{ to: "/settings/network", label: areaName("network") }}
      />
      {address.error && <Problem error={address.error} retry={() => void address.refetch()} />}
      {address.isPending && <Skeleton className="h-48 w-full max-w-[44rem]" />}
      {address.data && <Body view={address.data} />}
    </div>
  );
}

function Body({ view }: { view: AddressView }) {
  // The response policy can only include the address from before the edit.
  const [original] = useState(view.url);
  const { t } = useTranslation("settings");
  // Trusting a proxy from the check from away runs a check from home that failed for the same one again.
  const [homeAgain, setHomeAgain] = useState(0);
  return (
    <>
      <AddressSection view={view} />
      {view.way !== "home" && (
        <>
          {lookedUp(view) && (
            <Section id="address-health" title={t("address.health")}>
              <p role="status" className={healthTone[view.daily?.result ?? "found"]}>
                {view.daily
                  ? t(`address.daily.${view.daily.result}`, { when: at(view.daily.at) })
                  : t("address.daily.pending")}
              </p>
            </Section>
          )}
          {playsAway(view.way) && <AwaySection view={view} onHomeAgain={() => setHomeAgain((n) => n + 1)} />}
          <HomeSection
            key={view.url}
            view={view}
            changed={original !== view.url && view.url !== location.origin}
            again={homeAgain}
          />
        </>
      )}
    </>
  );
}

// ---- The address ----

/** What's being changed: the way picked, and the name typed for it. */
type Draft = { way: Way; typed: string };

function AddressSection({ view }: { view: AddressView }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const [draft, setDraft] = useState<Draft | null>(null);
  const [asking, setAsking] = useState<Ask | null>(null);
  const [saved, setSaved] = useState(false);
  const heading = useRef<HTMLHeadingElement>(null);
  const set = useMutation({
    mutationFn: (sent: { way: Way; name: string | null }) =>
      call(api.PUT("/api/v1/network/address", { body: { way: sent.way, name: sent.name } })),
    onMutate: () => setSaved(false),
    onSuccess: (answer) => {
      keepAddress(client, answer);
      // Who's signed in carries both addresses, for every page.
      void client.invalidateQueries({ queryKey: ["me"] });
      setDraft(null);
      setAsking(null);
      setSaved(true);
      say(
        answer.name ? t("address.saved", { name: answer.name, where: whereWords(answer.way) }) : t("address.savedHome"),
      );
      requestAnimationFrame(() => heading.current?.focus());
    },
  });
  const choose = (way: Way) => {
    set.reset();
    if (way === "home") {
      if (view.way === "home") return setDraft(null);
      return setAsking({ kind: "home", name: view.name ?? "" });
    }
    // A name of your own carries over between the ways that use one; Tailscale's ways use Tailscale's.
    const own = (w: Way) => w === "proxy" || w === "home_https";
    const typed =
      way === view.way || (own(way) && own(view.way))
        ? (view.name ?? "")
        : own(way)
          ? ""
          : (view.tailscale_name ?? (own(view.way) ? "" : (view.name ?? "")));
    setDraft({ way, typed });
  };
  const save = (name: string) => {
    if (!draft) return;
    const way = draft.way;
    const clean = name
      .trim()
      .replace(/^https?:\/\//i, "")
      .replace(/\/$/, "")
      .replace(/\.$/, "")
      .replace(/:0*443$/, "")
      .toLowerCase();
    // The same address the same way: nothing changes, and the checks stand.
    if (way === view.way && clean === view.name) return setDraft(null);
    const send = () => set.mutate({ way, name: clean });
    const internet = (next?: Ask) =>
      onInternet(way) && !onInternet(view.way) ? { kind: "internet" as const, name: clean, then: send, next } : null;
    const narrower = view.name && reach(way) < reach(view.way) ? way : null;
    // A new name leaves what was made at the old one behind, so it asks first.
    if (view.name && clean && clean !== view.name)
      return setAsking({
        kind: "move",
        from: view.name,
        to: clean,
        narrower,
        then: () => {
          const ask = internet();
          if (ask) setAsking(ask);
          else send();
        },
      });
    // Keeping the name but reaching fewer people asks first too.
    if (narrower) return setAsking({ kind: "narrow", name: clean, way: narrower, then: send });
    const ask = internet();
    if (ask) return setAsking(ask);
    send();
  };
  const where = whereWords(view.way);
  const changing = draft !== null || (view.way === "home" && view.changes);
  return (
    <section aria-labelledby="address" className="flex max-w-[44rem] flex-col gap-4 border-t border-line pt-6">
      <div className="flex flex-wrap items-center gap-3">
        <h2
          id="address"
          ref={heading}
          tabIndex={-1}
          className="scroll-mt-24 font-display text-subheading [overflow-wrap:anywhere] focus:outline-none"
        >
          {view.way === "home" ? (
            t("address.onlyAtHome")
          ) : (
            <Trans
              t={t}
              i18nKey="address.use"
              values={{ name: view.name, where }}
              components={{ name: <span className="font-mono" /> }}
            />
          )}
        </h2>
        <SavedMark shown={saved && !set.isPending} />
      </div>
      {view.way === "home" ? (
        <>
          <Addresses page given={{ main: view.url ?? null, local: view.local ?? null }} />
          <p className="text-base text-pretty text-ink-soft">{t("address.why")}</p>
        </>
      ) : (
        <dl className="flex flex-wrap gap-x-3 text-base">
          <dt className="text-ink-soft">{t("address.reachedThrough")}</dt>
          <dd className="text-ink">{t(`address.ways.${view.way}`)}</dd>
        </dl>
      )}
      {view.changes && changing ? (
        <>
          <Choice
            legend={t("address.ways.legend")}
            value={draft?.way ?? view.way}
            onChange={(way) => choose(way as Way)}
            options={WAYS.map((way) => ({
              value: way,
              label: t(`address.ways.${way}`),
              line: t(`address.ways.${way}Line`),
            }))}
          />
          {draft && draft.way !== "home" && (
            <SetUp
              key={draft.way}
              draft={draft}
              view={view}
              busy={set.isPending && !asking}
              error={asking ? undefined : set.error}
              forget={set.reset}
              onSave={save}
              onCancel={() => {
                setDraft(null);
                set.reset();
              }}
            />
          )}
        </>
      ) : view.way !== "home" ? (
        <div className="flex flex-wrap gap-3">
          {view.changes && (
            <Button kind="quiet" onClick={() => choose(view.way)}>
              {t("address.change")}
            </Button>
          )}
        </div>
      ) : null}
      {!view.changes && <Locked view={view} />}
      {view.way !== "home" && !draft && (
        <Addresses page given={{ main: view.url ?? null, local: view.local ?? null }} />
      )}
      {asking && (
        <Asking
          ask={asking}
          busy={set.isPending}
          error={set.error}
          onCancel={() => {
            setAsking(null);
            set.reset();
          }}
          onHome={() => set.mutate({ way: "home", name: null })}
        />
      )}
    </section>
  );
}

/** "at home", or "at home and away". */
function whereWords(way: Way): string {
  return way === "home_https" ? translate("settings:address.atHome") : translate("settings:address.atHomeAndAway");
}

/** Setting up a way: its guide, then the name, with what Bosh found filled in. */
function SetUp(props: {
  draft: Draft;
  view: AddressView;
  busy: boolean;
  error: unknown;
  /** Drops `error`. */
  forget: () => void;
  onSave: (name: string) => void;
  onCancel: () => void;
}) {
  const { t } = useTranslation("settings");
  const way = props.draft.way as Exclude<Way, "home">;
  const [typed, setTyped] = useState(props.draft.typed);
  const [bad, setBad] = useState(false);
  const found = (way === "tailscale" || way === "funnel") && props.view.tailscale_name === typed && !!typed;
  const hint = found ? t("address.nameHint.found") : t(`address.nameHint.${way === "funnel" ? "tailscale" : way}`);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const ok = looksLikeName(typed);
    setBad(!ok);
    if (!ok) return toError();
    if (!props.busy) props.onSave(typed);
  };
  const [form, toError] = useErrorFocus({ error: props.error, isPending: props.busy, reset: props.forget });
  const error = bad ? t("address.nameBad") : fieldError(props.error, "name");
  return (
    <form ref={form} onSubmit={submit} noValidate className="flex flex-col gap-4">
      <p>
        <a
          href={guideUrl(GUIDES[way])}
          target="_blank"
          rel="noopener noreferrer"
          className="inline-flex min-h-11 items-center gap-1 font-semibold"
        >
          {t(`address.setUp.${way}`)}
          <Icon name="external" className="size-4" />
          <span className="sr-only">{t("address.newTab")}</span>
        </a>
      </p>
      <Field
        label={t("address.name")}
        value={typed}
        autoFocus
        autoComplete="off"
        spellCheck={false}
        autoCapitalize="none"
        inputMode="url"
        className="max-w-[28rem] [&_input]:font-mono"
        error={error}
        hint={hint}
        onChange={(event) => {
          setTyped(event.target.value);
          setBad(false);
        }}
      />
      <div className="flex flex-wrap gap-3" data-nav-row="">
        <Button type="submit" kind="primary" busy={props.busy && t("address.saving")}>
          {t("address.useThis")}
        </Button>
        <Button kind="quiet" onClick={props.onCancel}>
          {t("address.cancel")}
        </Button>
      </div>
      {props.error != null && !fieldError(props.error, "name") && <Problem error={asError(props.error)} />}
    </form>
  );
}

/** A name with a dot, each label not starting or ending with a hyphen, a port if it needs one; never an IP address. */
function looksLikeName(typed: string): boolean {
  const name = typed
    .trim()
    .replace(/^https?:\/\//i, "")
    .replace(/\/$/, "")
    .replace(/\.$/, "")
    .toLowerCase();
  const label = "[a-z0-9](?:[a-z0-9-]*[a-z0-9])?";
  return new RegExp(`^${label}(?:\\.${label})+(?::\\d{1,5})?$`).test(name) && !/^[\d.]+(?::\d+)?$/.test(name);
}

type Ask =
  | { kind: "home"; name: string }
  | { kind: "internet"; name: string; then: () => void; next?: Ask }
  | { kind: "move"; from: string; to: string; narrower: Way | null; then: () => void }
  | { kind: "narrow"; name: string; way: Way; then: () => void };

/** What moving costs the passkeys made at `from`, where they belong there. */
function PasskeysLeft({ from }: { from: string }) {
  const { t } = useTranslation("settings");
  const settings = useQuery(signInSettingsQuery).data;
  const place = settings?.passkeys;
  if (!place || place.address !== `https://${from}`) return null;
  const count = settings.passkeys_made_at.find((m) => m.name === place.name)?.count ?? 0;
  return count > 0 ? <p>{t("address.move.passkeys", { count })}</p> : null;
}

function Asking(props: { ask: Ask; busy: boolean; error: unknown; onCancel: () => void; onHome: () => void }) {
  const { t } = useTranslation("settings");
  const { ask } = props;
  const busy = props.busy && t("address.saving");
  const common = { busy, error: props.error, onCancel: props.onCancel };
  const narrowLine = (way: Way) => (way === "home_https" ? t("address.narrow.home") : t("address.narrow.tailscale"));
  switch (ask.kind) {
    case "home":
      return (
        <AskFirst
          {...common}
          title={t("address.toHome.title")}
          confirm={t("address.toHome.confirm")}
          onConfirm={props.onHome}
        >
          <p>
            <Trans t={t} i18nKey="address.toHome.more" values={{ name: ask.name }} components={{ mono }} />
          </p>
        </AskFirst>
      );
    case "internet":
      return (
        <AskFirst
          {...common}
          kind="primary"
          title={t("address.internet.title", { name: ask.name })}
          confirm={t("address.internet.confirm", { name: ask.name })}
          onConfirm={ask.then}
        >
          <ul className="flex list-disc flex-col gap-1 pl-5">
            <li>{t("address.internet.guess")}</li>
            <li>{t("address.internet.apps")}</li>
            <li>{t("address.internet.everyone")}</li>
          </ul>
        </AskFirst>
      );
    case "move":
      return (
        <AskFirst
          {...common}
          title={t("address.move.title", { from: ask.from, to: ask.to })}
          confirm={t("address.move.confirm", { to: ask.to })}
          onConfirm={ask.then}
        >
          <p>
            <Trans t={t} i18nKey="address.move.more" values={{ from: ask.from, to: ask.to }} components={{ mono }} />
          </p>
          <PasskeysLeft from={ask.from} />
          {ask.narrower && <p>{narrowLine(ask.narrower)}</p>}
        </AskFirst>
      );
    case "narrow":
      return (
        <AskFirst
          {...common}
          kind="primary"
          title={ask.way === "home_https" ? t("address.narrow.homeTitle") : t("address.narrow.tailscaleTitle")}
          confirm={ask.way === "home_https" ? t("address.narrow.homeConfirm") : t("address.narrow.tailscaleConfirm")}
          onConfirm={ask.then}
        >
          <p>
            {ask.way === "home_https" && (
              <>
                <Trans t={t} i18nKey="address.narrow.keeps" values={{ name: ask.name }} components={{ mono }} />{" "}
              </>
            )}
            {narrowLine(ask.way)}
          </p>
        </AskFirst>
      );
  }
}

/** The address is only read and checked here: the server's environment sets it, or the owner alone changes it. */
function Locked({ view: { owner, set_by } }: { view: AddressView }) {
  const { t } = useTranslation("settings");
  if (set_by) return <SetByEnvironment variables={["BOSH_ADDRESS", "BOSH_ADDRESS_WAY"]} />;
  return <LockedLine>{owner ? t("address.ownerOnly", { owner }) : t("address.ownerOnlyNoName")}</LockedLine>;
}

// ---- What each check says ----

type StepState = "ok" | "bad" | "warn" | "busy" | "wait";
type Step = { state: StepState; title: ReactNode; detail?: ReactNode };

const STEP_ICON = { ok: "check", bad: "close", warn: "alert", busy: null, wait: "minus" } as const;

/** A report, step by step: what passed, failed or waits. */
function Steps({ steps, label }: { steps: Step[]; label: string }) {
  const { t } = useTranslation("settings");
  return (
    <ul aria-label={label} className="flex flex-col">
      {steps.map((step, i) => {
        const icon = STEP_ICON[step.state];
        return (
          <li key={i} className="flex items-start gap-3 border-t border-line py-2.5 first:border-t-0">
            <span
              className={cx(
                "grid size-6.5 flex-none place-items-center rounded-full",
                step.state === "ok" && "bg-tint-soft text-primary-strong",
                step.state === "bad" && "bg-danger-soft text-danger",
                step.state === "warn" && "bg-caution-soft text-caution",
                (step.state === "busy" || step.state === "wait") && "bg-well text-ink-soft",
              )}
            >
              {icon ? <Icon name={icon} className="size-4" /> : <Spinner className="size-4" />}
              <span className="sr-only">{t(`address.state.${step.state}`)}: </span>
            </span>
            <span className={cx("flex min-w-0 flex-col gap-0.5", step.state === "wait" && "text-muted")}>
              <strong className="font-medium [overflow-wrap:anywhere]">{step.title}</strong>
              {step.detail && <small className="text-sm [overflow-wrap:anywhere] text-muted">{step.detail}</small>}
            </span>
          </li>
        );
      })}
    </ul>
  );
}

/** What to do, a list of fixes, with the guide's section where it helps. */
function Fixes({ items, either, guide }: { items: ReactNode[]; either?: boolean; guide?: string }) {
  const { t } = useTranslation("settings");
  if (!items.length) return null;
  return (
    <div className="flex flex-col gap-2 rounded-md bg-sunken px-4 py-3">
      <h3 className="text-sm font-semibold text-ink-soft">
        {either ? t("address.whatToDoEither") : t("address.whatToDo")}
      </h3>
      <ul className="flex list-disc flex-col gap-1.5 pl-5 text-base text-pretty">
        {items.map((item, i) => (
          <li key={i}>{item}</li>
        ))}
      </ul>
      {guide && (
        <a href={guideUrl(guide)} target="_blank" rel="noopener noreferrer" className={cx("self-start", TEXT_LINK)}>
          {t("address.howToDoIt")}
          <span className="sr-only"> {t("address.newTab")}</span>
        </a>
      )}
    </div>
  );
}

const T = ({ k, values }: { k: string; values?: Record<string, unknown> }) => {
  const { t } = useTranslation("settings");
  // Keys built from a check's outcome and step.
  return <Trans t={t} i18nKey={k as never} values={values} components={{ mono, strong: <strong /> }} />;
};

// ---- The check from away ----

function AwaySection({ view, onHomeAgain }: { view: AddressView; onHomeAgain: () => void }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const asks = awayAsks(view);
  const proxies = useQuery({ ...proxiesQuery, enabled: !!asks });
  const heading = `away-check`;
  const answer = (said?: (v: AddressView) => string | null) => ({
    onSuccess: (v: AddressView) => {
      keepAddress(client, v);
      const words = said?.(v);
      if (words) say(words);
    },
  });
  const start = useMutation({
    mutationFn: (force: boolean) => call(api.POST("/api/v1/network/address/away-check", { body: { force } })),
    ...answer((v) => (v.open ? t("address.away.shownSaid") : null)),
  });
  const cancel = useMutation({
    mutationFn: () => call(api.DELETE("/api/v1/network/address/away-check")),
    ...answer(),
  });
  const again = useMutation({
    mutationFn: () => call(api.POST("/api/v1/network/address/away-check/again")),
    ...answer((v) => (v.open ? t("address.away.shownSaid") : null)),
  });
  const told = useMutation({
    mutationFn: (shown: "unreachable" | "not_found" | "certificate" | "other_server") =>
      call(api.POST("/api/v1/network/address/away-check/told", { body: { shown } })),
    ...answer(),
  });
  // Whether a phone came through a proxy that hid it: it reached the name, so where that leads isn't in question.
  const came =
    view.open?.phase === "through_proxy" ||
    view.away?.outcome === "untrusted_proxy" ||
    view.away?.outcome === "proxy_silent";
  // The code still open, for the phone that has its page open; else a new one.
  const showAgain = async () => {
    if (view.open) {
      const shown = await call(api.POST("/api/v1/network/address/away-check/again"));
      if (shown.open) return shown;
    }
    return call(api.POST("/api/v1/network/address/away-check", { body: { force: came } }));
  };
  const codeAgain = useMutation({
    mutationFn: showAgain,
    ...answer((v) => (v.open ? t("address.away.shownSaid") : null)),
  });
  // From a button that isn't about a code showing: the phone that came still has its page open.
  const checkPhone = () => (came ? codeAgain.mutate() : start.mutate(false));
  const checkingPhone = start.isPending || codeAgain.isPending;
  // The proxy just trusted here, said beside the code that shows for it.
  const [trusted, setTrusted] = useState<{ address: string; check: string } | null>(null);
  const trust = useMutation({
    mutationFn: async (address: string) => {
      const homeToo = view.home_proxy?.address === address;
      await trustProxy(client, address);
      // Trusted now, whether or not a code can be shown.
      void client.cancelQueries({ queryKey: addressQuery.queryKey });
      try {
        return { shown: await showAgain(), homeToo };
      } catch (error) {
        void client.invalidateQueries({ queryKey: addressQuery.queryKey });
        if (homeToo) onHomeAgain();
        throw error;
      }
    },
    onSuccess: ({ shown: v, homeToo }, address) => {
      keepAddress(client, v);
      setTrusted(v.open ? { address, check: v.open.id } : null);
      say(
        t(
          v.open?.phase !== "waiting"
            ? "address.away.trustedSaid"
            : v.open.again
              ? "address.away.trustedAgainSaid"
              : "address.away.trustedShownSaid",
          { address },
        ),
      );
      if (homeToo) onHomeAgain();
    },
  });
  // What the phone found, said as it comes in: each phone a proxy hid, too.
  const phase = view.open?.phase;
  const outcome = view.away?.outcome;
  const found = `${phase} ${phase === "through_proxy" ? view.away?.at : ""}`;
  const was = useRef({ phase, found });
  useEffect(() => {
    if (was.current.found === found) return;
    if (phase === "running") say(t("address.away.runningSaid"));
    else if (phase === "through_proxy") {
      if (outcome === "untrusted_proxy") say(t("address.away.proxyCameSaid"));
      else if (outcome === "proxy_silent") say(t("address.away.silentSaid"));
    } else if (!phase && was.current.phase === "running")
      say(outcome === "passed" ? t("address.away.passedSaid") : t("address.away.doneSaid"));
    was.current = { phase, found };
  }, [phase, found, say, t, outcome]);
  // Only the latest press's: an earlier one's failure is over once another works.
  const failure = [cancel, again, told, codeAgain, trust].reduce<{ error: Error | null; submittedAt: number }>(
    (last, next) => (next.submittedAt > last.submittedAt ? next : last),
    start,
  ).error;
  const standing = awayStanding(view);
  const report = view.away;
  const open = showing(view);
  const focus = useHeadingFocus();
  const pill = open ? (
    <Badge>
      <span className="inline-flex items-center gap-1.5">
        <Spinner className="size-3" />
        {t("address.pill.checking")}
      </span>
    </Badge>
  ) : asks || (report && cantTell(report)) ? (
    <Badge tone="caution">{t("address.pill.notChecked")}</Badge>
  ) : !report ? null : report.outcome === "passed" ? (
    <Badge tone="ok">{t("address.pill.passed")}</Badge>
  ) : report.outcome === "slow" ? (
    <Badge tone="caution">{t("address.pill.slow")}</Badge>
  ) : report.outcome === "elsewhere" ? (
    <Badge tone="caution">{t("address.pill.fromPhone")}</Badge>
  ) : standing === "failed" ? (
    <Badge tone="bad">{t("address.pill.failed")}</Badge>
  ) : null;
  const badge = (
    <>
      {pill}
      <SavedMark shown={!!open && trusted?.check === open.id}>
        {t("address.away.trusted", { address: trusted?.address })}
      </SavedMark>
    </>
  );
  const lastPassed = report && (report.outcome === "passed" || report.outcome === "slow") && (
    <p className="text-sm text-muted">
      {t(report.in_doubt ? "address.lastPassedInDoubt" : "address.lastPassed", { when: at(report.at) })}
    </p>
  );
  return (
    <Section id={heading} title={t("address.away.title")} badge={badge} focus={focus}>
      {open ? (
        <>
          {lastPassed}
          <Open
            key={`${open.id} ${open.opened_at}`}
            view={view}
            open={open}
            onCancel={() => cancel.mutate()}
            cancelling={cancel.isPending}
            onAgain={() => again.mutate()}
            onNew={() => start.mutate(true)}
            onTold={(shown) => told.mutate(shown)}
            telling={told.isPending}
          />
        </>
      ) : asks ? (
        <>
          {lastPassed}
          <Hidden
            proxy={asks}
            tried={report?.outcome === "untrusted_proxy" ? report.at : undefined}
            mayTrust={!!proxies.data?.changes}
            busy={checkingPhone}
            onCheck={checkPhone}
          >
            {proxies.data ? (
              <TrustNotice
                proxy={asks}
                proxies={proxies.data}
                why={t("address.away.proxyWhy")}
                busy={trust.isPending}
                onTrust={() => trust.mutate(asks.address)}
              />
            ) : (
              proxies.error != null && <Problem error={asError(proxies.error)} retry={() => void proxies.refetch()} />
            )}
          </Hidden>
        </>
      ) : report?.outcome === "proxy_silent" && view.away_proxy ? (
        <Hidden silent proxy={view.away_proxy} tried={report.at} busy={checkingPhone} onCheck={checkPhone}>
          <p className="text-base text-ink-soft">
            <T k="address.away.silentDo" />
          </p>
        </Hidden>
      ) : report && !cantTell(report) ? (
        <AwayReport view={view} report={report} starting={start.isPending} onStart={(force) => start.mutate(force)} />
      ) : (
        <>
          {report?.in_doubt ? lastPassed : <p className="text-base text-ink-soft">{t("address.notChecked")}</p>}
          <div>
            <Button kind="primary" busy={checkingPhone && t("address.away.starting")} onClick={checkPhone}>
              {t("address.away.start")}
            </Button>
          </div>
        </>
      )}
      {failure != null && <Problem error={asError(failure)} />}
    </Section>
  );
}

/**
 * Bosh can't tell a phone at home from one away: every one comes through a
 * proxy that hides where it is. One caution, what to do, and a way to check
 * again, which is never the main button.
 */
function Hidden(props: {
  /** Bosh trusts the proxy, which gave no address. */
  silent?: boolean;
  proxy: SuggestedProxy;
  /** When a phone came through it; none while only requests seem to. */
  tried?: number;
  /** Whether whoever's asking could trust it here, so was asked whose it is. */
  mayTrust?: boolean;
  busy: boolean;
  onCheck: () => void;
  children: ReactNode;
}) {
  const { t } = useTranslation("settings");
  const { tried, proxy } = props;
  const came = tried != null;
  const where = { address: proxy.address, place: placeIn(proxy.place) };
  return (
    <>
      <Steps
        label={t("address.away.found")}
        steps={[
          {
            state: "warn",
            title: t(
              props.silent ? "address.away.silent" : came ? "address.away.proxyCame" : "address.away.proxyFirst",
            ),
            detail: <T k={came ? "address.away.proxyThrough" : "address.away.proxyFirstFrom"} values={where} />,
          },
        ]}
      />
      {props.children}
      <p className="text-sm text-muted">
        {came
          ? t("address.away.tried", { when: at(tried) })
          : t(props.mayTrust ? "address.away.stillCheck" : "address.away.stillCheckOnly")}
      </p>
      <div>
        <Button kind="secondary" busy={props.busy && t("address.away.starting")} onClick={props.onCheck}>
          {came ? t("address.checkAgain") : t("address.away.start")}
        </Button>
      </div>
    </>
  );
}

type Shown = "unreachable" | "not_found" | "certificate" | "other_server";

/** A check open: the code to scan or type, while it waits for the phone and runs. */
function Open(props: {
  view: AddressView;
  open: NonNullable<AddressView["open"]>;
  onCancel: () => void;
  cancelling: boolean;
  onAgain: () => void;
  onNew: () => void;
  onTold: (shown: Shown) => void;
  telling: boolean;
}) {
  const { t } = useTranslation("settings");
  const { view, open } = props;
  const name = view.name ?? "";
  // Two minutes on, and no phone yet: what did it show?
  const [late, setLate] = useState(() => Date.now() > open.opened_at + NO_SHOW_MS);
  useUntil(late ? null : open.opened_at + NO_SHOW_MS, () => setLate(true));
  // Five minutes on, and a phone that started hasn't reported: it stopped partway.
  const [stalled, setStalled] = useState(() => Date.now() > open.opened_at + STALLED_MS);
  useUntil(stalled ? null : open.opened_at + STALLED_MS, () => setStalled(true));
  const legend = useId();
  if (open.phase === "at_home")
    return (
      <Notice
        tone="caution"
        title={t("address.away.atHome")}
        action={
          <Button kind="secondary" onClick={props.onAgain}>
            {t("address.away.again")}
          </Button>
        }
      >
        <p>{t("address.away.atHomeMore")}</p>
      </Notice>
    );
  return (
    <div className="flex flex-wrap items-start gap-6">
      <QrCode text={open.link} label={t("address.away.qrLabel", { name })} />
      <div className="flex min-w-0 flex-1 basis-64 flex-col gap-3" role="status">
        <p className="text-md font-semibold text-pretty">
          {open.again && open.phase === "waiting"
            ? t("address.away.scanAgain")
            : view.way === "tailscale"
              ? t("address.away.scanTailscale")
              : t("address.away.scan")}
        </p>
        <p className="text-base text-ink-soft">
          <Trans
            t={t}
            i18nKey="address.away.or"
            values={{ page: bare(open.page), code: open.code }}
            components={{ mono, code: <span className="font-mono text-md font-semibold tracking-wider text-ink" /> }}
          />
        </p>
        {open.phase === "waiting" && view.way !== "tailscale" && (
          <p className="flex flex-wrap items-center gap-x-3 gap-y-1">
            <a
              href={open.link}
              target="_blank"
              rel="noopener"
              className="inline-flex min-h-11 items-center gap-1 font-semibold"
            >
              {t("address.away.here")}
              <Icon name="external" className="size-4" />
              <span className="sr-only">{t("address.newTab")}</span>
            </a>
            <span className="text-sm text-muted">{t("address.away.wifiOff")}</span>
          </p>
        )}
        {open.phase === "waiting" && !late && (
          <p className="flex items-center gap-2 text-base text-ink-soft">
            <Spinner />
            {t("address.away.waiting")}
          </p>
        )}
        {open.phase === "running" && !stalled && (
          <p className="flex items-center gap-2 text-base text-ink-soft">
            <Spinner />
            {t("address.away.running")}
          </p>
        )}
        {open.phase === "running" && stalled && (
          <p className="flex flex-wrap items-center gap-x-3 gap-y-2 text-base text-ink-soft">
            {t("address.away.stalled")}
            <Button kind="secondary" onClick={props.onNew}>
              {t("address.away.newCode")}
            </Button>
          </p>
        )}
        {open.phase === "waiting" && late && (
          <fieldset className="flex flex-col gap-2" aria-describedby={legend}>
            <legend id={legend} className="mb-1 text-base font-semibold text-pretty">
              {t("address.away.noShow")}
            </legend>
            <div className="flex flex-wrap gap-2">
              {(["unreachable", "not_found", "certificate", "other_server"] as const).map((shown) => (
                <Button key={shown} kind="secondary" disabled={props.telling} onClick={() => props.onTold(shown)}>
                  {t(`address.away.told.${shown}`)}
                </Button>
              ))}
            </div>
          </fieldset>
        )}
        <div>
          <Button kind="quiet" busy={props.cancelling && t("address.away.cancel")} onClick={props.onCancel}>
            {t("address.away.cancel")}
          </Button>
        </div>
      </div>
    </div>
  );
}

/** The last check from away: what it found, and what to do. */
function AwayReport(props: {
  view: AddressView;
  report: AwayCheck;
  starting: boolean;
  onStart: (force: boolean) => void;
}) {
  const { t } = useTranslation("settings");
  const { view, report } = props;
  const name = report.name;
  const server = serverAt(view);
  const tailscale = view.way === "tailscale" || view.way === "funnel";
  const ok = (key: string, detail?: ReactNode): Step => ({ state: "ok", title: <T k={key} />, detail });
  const wait = (key: string): Step => ({ state: "wait", title: <T k={key} /> });
  const p = "address.away.step.";
  const speed = (state: StepState): Step => ({
    state,
    title: t("address.away.step.mbps", { mbps: report.mbps ?? 0 }),
    detail: report.enough_for ? t(`address.away.enough.${report.enough_for}`) : undefined,
  });
  const order: Step[] = [
    ok(`${p}reach`, report.round_trip_ms != null ? t(`${p}reachIn`, { ms: report.round_trip_ms }) : undefined),
    ok(`${p}cert`, <T k={`${p}certFor`} values={{ name }} />),
    ok(`${p}right`, t(`${p}rightMore`)),
    report.mbps != null ? speed("ok") : wait(`${p}speed`),
    ok(`${p}outside`, t(`${p}outsideMore`)),
  ];
  const waiting = [wait(`${p}reach`), wait(`${p}cert`), wait(`${p}right`), wait(`${p}speed`), wait(`${p}outside`)];
  // The steps up to `upto`, then `failed` there, and the rest not reached.
  const upto = (n: number, failed: Step) => [...order.slice(0, n), failed, ...waiting.slice(n + 1)];
  const bad = (key: string, detail: ReactNode): Step => ({
    state: "bad",
    title: <T k={key} values={{ name }} />,
    detail,
  });
  let steps: Step[] = [];
  let fixes: ReactNode[] = [];
  let force = false;
  switch (report.outcome) {
    case "passed":
      steps = order;
      break;
    case "slow":
      steps = [...order.slice(0, 3), speed("warn"), order[4]!];
      fixes = [
        t("address.away.fix.slow"),
        view.way === "funnel" ? (
          t("address.away.fix.slowFunnel")
        ) : (
          <Trans
            t={t}
            i18nKey="address.away.fix.slowGuests"
            components={{ users: <Link to="/settings/users" className={NOTE_LINK} /> }}
          />
        ),
      ];
      break;
    case "unreachable":
      steps = upto(0, bad(`${p}unreachable`, <T k={`${p}unreachableMore`} values={{ name }} />));
      fixes = tailscale
        ? [
            view.way === "funnel"
              ? t("address.away.fix.unreachableTailscale")
              : t("address.away.fix.unreachableTailscaleOnly"),
          ]
        : [
            server ? <T k="address.away.fix.forward" values={{ server }} /> : t("address.away.fix.forwardNoAddress"),
            t("address.away.fix.shared"),
          ];
      break;
    case "certificate":
      steps = upto(1, bad(`${p}certificate`, <T k={`${p}certificateMore`} values={{ name }} />));
      fixes = [tailscale ? t("address.away.fix.certTailscale") : <T k="address.away.fix.cert" values={{ name }} />];
      break;
    case "other_server":
      steps = upto(2, bad(`${p}otherServer`, t(`${p}otherServerMore`)));
      fixes = [
        server ? (
          <T k="address.away.fix.other" values={{ name, server }} />
        ) : (
          <T k="address.away.fix.otherNoAddress" values={{ name }} />
        ),
      ];
      break;
    case "taken_for_home":
      steps = upto(
        4,
        bad(
          `${p}takenForHome`,
          report.seen ? (
            <T k={`${p}takenForHomeMore`} values={{ seen: report.seen }} />
          ) : (
            t(`${p}takenForHomeNoAddress`)
          ),
        ),
      );
      fixes = [
        <Trans
          key="home"
          t={t}
          i18nKey="address.away.fix.home"
          components={{ proxies: <Link to="/settings/network#reverse-proxies" className={NOTE_LINK} /> }}
        />,
      ];
      break;
    case "not_found": {
      steps = [bad(`${p}notFound`, report.by === "told" ? t(`${p}notFoundTold`) : t(`${p}notFoundMore`))];
      const { host, domain } = split(name);
      fixes =
        view.way === "funnel"
          ? [<T key="f" k="address.away.fix.dnsTailscale" values={{ name }} />]
          : [
              view.home_address ? (
                <T key="r" k="address.away.fix.dnsRecord" values={{ domain, host, home: view.home_address }} />
              ) : (
                <T key="r" k="address.away.fix.dnsRecordNoHome" values={{ domain, host }} />
              ),
              t("address.away.fix.dnsDynamic"),
            ];
      force = true;
      break;
    }
    case "elsewhere": {
      const { host } = split(name);
      steps = [
        {
          state: "warn",
          title: <T k={`${p}elsewhere`} values={{ name, to: andList(report.leads_to ?? []) }} />,
          detail: <T k={`${p}elsewhereMore`} values={{ home: view.home_address ?? "" }} />,
        },
      ];
      fixes = view.home_address
        ? [<T key="e" k="address.away.fix.elsewhere" values={{ host, home: view.home_address }} />]
        : [];
      force = true;
      break;
    }
  }
  const passed = report.outcome === "passed";
  const failed = awayStanding(view) === "failed";
  const fromPhone = report.by === "phone";
  return (
    <>
      {passed ? (
        <>
          <p className="text-base text-ink-soft">
            {report.round_trip_ms != null
              ? t("address.away.passedLine", { ms: report.round_trip_ms, mbps: report.mbps ?? 0 })
              : t("address.away.passedLineNoTime", { mbps: report.mbps ?? 0 })}
          </p>
          <details className="group">
            <summary className="inline-flex min-h-11 cursor-pointer items-center font-semibold">
              {t("address.whatWasChecked")}
            </summary>
            <Steps steps={steps} label={t("address.away.title")} />
          </details>
        </>
      ) : (
        <Steps steps={steps} label={t("address.away.title")} />
      )}
      <Fixes items={fixes} />
      {!force && (
        <p className="text-sm text-muted">
          {failed
            ? fromPhone
              ? t("address.checkedPhone", { when: at(report.at) })
              : t("address.checked", { when: at(report.at) })
            : fromPhone
              ? t("address.lastCheckedPhone", { when: at(report.at) })
              : t("address.lastChecked", { when: at(report.at) })}
        </p>
      )}
      <div>
        <Button
          kind={failed || report.outcome === "elsewhere" ? "primary" : "secondary"}
          busy={props.starting && t("address.away.starting")}
          onClick={() => props.onStart(force)}
        >
          {force ? t("address.away.start") : t("address.checkAgain")}
        </Button>
      </div>
    </>
  );
}

// ---- The check from home ----

function HomeSection({ view, changed, again }: { view: AddressView; changed: boolean; again: number }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const proxies = useQuery({ ...proxiesQuery, enabled: view.home?.outcome === "proxy" });
  // A browser can deliver its CSP event well after fetch rejects.
  // Keep listening until the next attempt or a change of address.
  const [blocked, setBlocked] = useState(false);
  const checking = useRef<string | null>(null);
  const heard = useRef(() => {});
  useEffect(() => {
    const onBlocked = (event: SecurityPolicyViolationEvent) => {
      if (!checking.current || event.effectiveDirective !== "connect-src" || event.disposition === "report") return;
      if (URL.canParse(event.blockedURI) && new URL(event.blockedURI).origin === checking.current) {
        checking.current = null;
        setBlocked(true);
        heard.current();
      }
    };
    document.addEventListener("securitypolicyviolation", onBlocked);
    return () => document.removeEventListener("securitypolicyviolation", onBlocked);
  }, []);
  const run = useMutation({
    mutationFn: async () => {
      if (changed) throw new Error(t("address.home.reload"));
      checking.current = null;
      setBlocked(false);
      // Whose check it is, however long the page takes to be reached.
      const tell = forNow((nonce: string, reached: boolean) =>
        call(
          api.POST("/api/v1/network/address/home-check/{nonce}", { params: { path: { nonce } }, body: { reached } }),
        ),
      );
      const started = await call(api.POST("/api/v1/network/address/home-check"));
      checking.current = new URL(started.url).origin;
      let reached = false;
      try {
        const answer = await fetch(started.url, { cache: "no-store", credentials: "omit" });
        checking.current = null;
        reached = answer.ok;
      } catch {
        // Usually it comes a moment later: waited for, so the server doesn't keep a check this page blocked as failed.
        if (checking.current)
          await new Promise<void>((resolve) => {
            heard.current = resolve;
            setTimeout(resolve, 500);
          });
        if (!checking.current) throw new Error(t("address.home.reload"));
      }
      return tell(started.nonce, reached);
    },
    onSuccess: (answer) => {
      keepAddress(client, answer);
      const standing = homeStanding(answer);
      say(
        standing === "failed"
          ? t("address.home.failedSaid")
          : answer.home?.outcome === "tailscale"
            ? t("address.home.tailscaleSaid")
            : answer.home?.outcome === "proxy_silent"
              ? t("address.home.silentSaid")
              : t("address.home.passedSaid"),
      );
    },
  });
  // With a proxy just trusted, Bosh may see that this browser is away, where the check can't run.
  const nowAway = async () => {
    const seen = await readPressed(client, { ...addressQuery, staleTime: 0 }).catch(() =>
      client.getQueryData<AddressView>(addressQuery.queryKey),
    );
    return seen?.browser.at === "away";
  };
  const trust = useMutation({
    mutationFn: async (proxy: string) => {
      await trustProxy(client, proxy);
      return nowAway();
    },
    onSuccess: (isAway, proxy) => {
      if (isAway) say(t("address.away.trustedSaid", { address: proxy }));
      else {
        say(t("address.home.fix.trustedSaid", { proxy }));
        run.mutate();
      }
    },
  });
  // Asked for by the check from away, which trusted the proxy this one failed for.
  const asked = useRef(again);
  const runAgain = useEffectEvent(async () => {
    if (!(await nowAway())) run.mutate();
  });
  useEffect(() => {
    if (asked.current === again) return;
    asked.current = again;
    void runAgain();
  }, [again]);
  const away = view.browser.at === "away";
  // Only the latest press's: a trust that failed is over once a check runs.
  const failure = trust.submittedAt > run.submittedAt ? trust.error : run.error;
  const error = blocked ? new Error(t("address.home.reload")) : failure;
  const report = run.isPending || blocked ? null : view.home;
  const standing = homeStanding(view);
  const pill = run.isPending ? (
    <Badge>
      <span className="inline-flex items-center gap-1.5">
        <Spinner className="size-3" />
        {t("address.pill.checking")}
      </span>
    </Badge>
  ) : !report ? null : standing === "failed" ? (
    <Badge tone="bad">{t("address.pill.failed")}</Badge>
  ) : report.outcome === "proxy_silent" ? (
    <Badge tone="caution">{t("address.pill.notChecked")}</Badge>
  ) : report.outcome === "tailscale" ? (
    <Badge tone="caution">{t("address.pill.tailscale")}</Badge>
  ) : (
    <Badge tone="ok">{t("address.pill.passed")}</Badge>
  );
  const awayFirst = playsAway(view.way) && awayStanding(view) !== "passed";
  const focus = useHeadingFocus();
  return (
    <Section id="home-check" title={t("address.home.title")} badge={pill} focus={focus}>
      {run.isPending ? (
        <div role="status">
          <Steps
            label={t("address.home.title")}
            steps={[
              {
                state: "busy",
                title: <T k="address.home.running" values={{ name: view.name ?? "" }} />,
              },
              { state: "wait", title: t("address.home.devicesWeek") },
            ]}
          />
        </div>
      ) : away ? (
        <>
          <p className="text-base text-ink-soft">
            {view.browser.address ? (
              <Trans
                t={t}
                i18nKey="address.home.isAway"
                values={{ address: view.browser.address }}
                components={{ mono }}
              />
            ) : (
              t("address.home.isAwayNoAddress")
            )}
          </p>
          <div>
            <Button kind="secondary" disabled>
              {t("address.home.start")}
            </Button>
          </div>
        </>
      ) : report ? (
        <HomeReport
          view={view}
          report={report}
          onRun={() => run.mutate()}
          trust={
            !view.home_proxy ? null : awayAsks(view)?.address === view.home_proxy.address ? (
              // Asked once on the page: trusting it there checks from home again too.
              <p className="text-base text-ink-soft">{t("address.home.fix.seeAway")}</p>
            ) : (
              proxies.data && (
                <TrustNotice
                  proxy={view.home_proxy}
                  proxies={proxies.data}
                  why={t("address.home.fix.trustMore")}
                  busy={trust.isPending}
                  onTrust={() => trust.mutate(view.home_proxy!.address)}
                />
              )
            )
          }
        />
      ) : (
        <>
          <p className="text-base text-ink-soft">{t("address.notChecked")}</p>
          <div>
            <Button kind={awayFirst ? "secondary" : "primary"} onClick={() => run.mutate()}>
              {t("address.home.start")}
            </Button>
          </div>
        </>
      )}
      {error != null && <Problem error={asError(error)} />}
      {report?.outcome === "proxy" && proxies.error != null && (
        <Problem error={asError(proxies.error)} retry={() => void proxies.refetch()} />
      )}
    </Section>
  );
}

function HomeReport(props: {
  view: AddressView;
  report: HomeCheck;
  onRun: () => void;
  /** For one that came through a proxy Bosh doesn't trust: the question, or where it's asked. */
  trust: ReactNode;
}) {
  const { t } = useTranslation("settings");
  const { view, report } = props;
  const name = report.name;
  const from = report.from ?? "";
  const server = serverAt(view);
  const p = "address.home.step.";
  const longWay = report.long_way ?? [];
  const tailscaleWay = view.way === "tailscale" || view.way === "funnel";
  const devices: Step = longWay.length
    ? {
        state: "bad",
        title:
          longWay.length === 1
            ? t(`${p}cameLongWayAt`, { device: longWay[0]!.device, when: at(longWay[0]!.at) })
            : t(`${p}cameLongWay`, { devices: andList(longWay.slice(0, 4).map((d) => d.device)) }),
      }
    : {
        state: "ok",
        title: t("address.home.devicesWeek"),
        detail: report.outcome === "tailscale" ? t(`${p}noneLongTailscale`) : t(`${p}noneLong`),
      };
  const through = view.home_proxy && (
    <T
      k="address.away.proxyThrough"
      values={{ address: view.home_proxy.address, place: placeIn(view.home_proxy.place) }}
    />
  );
  let first: Step;
  switch (report.outcome) {
    case "passed":
      first = {
        state: "ok",
        title: t(`${p}direct`),
        detail: report.via ? (
          <T k={`${p}directVia`} values={{ from, via: report.via }} />
        ) : (
          <T k={`${p}directFrom`} values={{ from }} />
        ),
      };
      break;
    case "tailscale":
      first = { state: "warn", title: t(`${p}tailscale`), detail: <T k={`${p}tailscaleMore`} values={{ from }} /> };
      break;
    case "long_way":
      first = { state: "bad", title: t(`${p}longWay`), detail: <T k={`${p}longWayMore`} values={{ from }} /> };
      break;
    case "proxy":
      first = {
        state: "bad",
        title: t(`${p}proxy`),
        detail: through,
      };
      break;
    case "proxy_silent":
      first = {
        state: "warn",
        title: t(`${p}silent`),
        detail: through,
      };
      break;
    case "unreachable":
      first = { state: "bad", title: <T k={`${p}unreachable`} values={{ name }} />, detail: t(`${p}unreachableMore`) };
      break;
    case "other_network":
      first = {
        state: "bad",
        title: t(`${p}otherNetwork`),
        detail: <T k={`${p}otherNetworkMore`} values={{ from }} />,
      };
      break;
  }
  const failed = homeStanding(view) === "failed";
  // It says nothing of this browser, though others may have come the long way.
  const silent = report.outcome === "proxy_silent";
  const steps =
    report.outcome === "unreachable" || report.outcome === "proxy" || (silent && !failed) ? [first] : [first, devices];
  const dns = server ? (
    <T key="d" k="address.home.fix.dns" values={{ name, server }} />
  ) : (
    <T key="d" k="address.home.fix.dnsNoAddress" values={{ name }} />
  );
  let fixes: ReactNode = null;
  if (report.outcome === "proxy") {
    fixes = props.trust;
  } else if (report.outcome === "other_network") {
    fixes = <Fixes items={[t("address.home.fix.otherNetwork")]} />;
  } else if (longWay.length && tailscaleWay) {
    fixes = (
      <Fixes
        items={[
          t("address.home.fix.funnelTv"),
          view.local ? (
            <T key="l" k="address.home.fix.funnelLocal" values={{ local: view.local }} />
          ) : (
            t("address.home.fix.funnelLocalNone")
          ),
        ]}
        guide={GUIDES.funnel.replace("#tailscale-funnel", "#at-home-with-funnel")}
      />
    );
  } else if (report.outcome === "long_way" || report.outcome === "unreachable" || longWay.length) {
    fixes = (
      <Fixes
        either
        items={[dns, <T key="n" k="address.home.fix.loopback" />]}
        guide={GUIDES.proxy.replace("#your-own-domain", "#at-home-with-your-domain")}
      />
    );
  }
  const passed = !failed && !silent;
  return (
    <>
      {passed ? (
        <>
          <p className="text-base text-ink-soft">
            {report.outcome === "tailscale" ? t("address.home.passedTailscale") : t("address.home.passed")}
          </p>
          <details>
            <summary className="inline-flex min-h-11 cursor-pointer items-center font-semibold">
              {t("address.whatWasChecked")}
            </summary>
            <Steps steps={steps} label={t("address.home.title")} />
          </details>
        </>
      ) : (
        <Steps steps={steps} label={t("address.home.title")} />
      )}
      {silent && (
        <p className="text-base text-ink-soft">
          <T k="address.home.silentDo" />
        </p>
      )}
      {fixes}
      <p className="text-sm text-muted">
        {!passed ? t("address.checked", { when: at(report.at) }) : t("address.lastChecked", { when: at(report.at) })}
      </p>
      <div>
        <Button kind={failed ? "primary" : "secondary"} onClick={props.onRun}>
          {t("address.checkAgain")}
        </Button>
      </div>
    </>
  );
}
