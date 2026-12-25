// The check from away, on the phone (DESIGN.md#boshs-address;
// specs/remote.md#the-check-from-away). The code in Settings → Network →
// Address opens `https://<address>/away-check#<check>.<key>` on a phone on
// mobile data; or the page asks for the short code. Nobody signs in: the
// check's one-time id and the server's key are in the address's fragment,
// which never reaches a proxy's logs. The page asks the server whether the
// phone is away, fetches the signed answer and checks it against the key,
// downloads 10 MB, reads what Jellyfin apps' sign-in screen lists, shows
// what it found, and sends it back through the same address.
import { useEffect, useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call, Failure } from "../api";
import { decimal } from "../format";
import { Button, cx, Field, Icon, Logo, mono, Spinner, usePageTitle } from "../ui";
import type { components } from "../schema";

type Outcome = components["schemas"]["AwayOutcome"];
type EnoughFor = components["schemas"]["EnoughFor"];

/** What the download weighs, as the server sends it. */
const DOWNLOAD_BYTES = 10_000_000;

/** The fragment's check id and key: `#<id>.<key>`. */
function fromFragment(): { check: string; key: string | null } | null {
  const fragment = globalThis.location?.hash.replace(/^#/, "") ?? "";
  if (!fragment) return null;
  const [check, key] = fragment.split(".");
  return check ? { check, key: key || null } : null;
}

const fromBase64Url = (text: string) =>
  Uint8Array.from(atob(text.replace(/-/g, "+").replace(/_/g, "/")), (c) => c.charCodeAt(0));

/** A nonce of base64url's letters, as the signed answer takes. */
function nonce(): string {
  const bytes = crypto.getRandomValues(new Uint8Array(12));
  return btoa(String.fromCharCode(...bytes))
    .replace(/\+/g, "-")
    .replace(/\//g, "_")
    .replace(/=+$/, "");
}

/**
 * Whether the signed answer is the server's, by its key: true or false;
 * null without a key (a typed code) or where the browser can't check Ed25519.
 */
async function signedBy(
  key: string | null,
  address: string,
  asked: string,
  signature: string,
): Promise<boolean | null> {
  if (!key) return null;
  let imported: CryptoKey;
  try {
    imported = await crypto.subtle.importKey("raw", fromBase64Url(key), { name: "Ed25519" }, false, ["verify"]);
  } catch {
    return null;
  }
  try {
    const message = new TextEncoder().encode(`bosh away-check v1\n${address}\n${asked}`);
    return await crypto.subtle.verify({ name: "Ed25519" }, imported, fromBase64Url(signature), message);
  } catch {
    return false;
  }
}

type StepState = "ok" | "bad" | "warn" | "busy" | "wait";
type Step = { state: StepState; title: ReactNode; detail?: ReactNode; extra?: ReactNode };

/** Where the check is. */
type Stage =
  | { kind: "code"; error?: string }
  | { kind: "starting" }
  | { kind: "running"; ms?: number; signed?: boolean | null; done?: number; speed?: number }
  | { kind: "done"; ms: number; signed: boolean | null; mbps: number; outcome: Outcome; enough: EnoughFor | null }
  | { kind: "home"; seen: string | null }
  | { kind: "wifi" }
  // Bosh can't tell where the phone is: through a proxy it doesn't trust, or a silent one.
  | { kind: "hidden"; silent: boolean; again: () => void }
  | { kind: "unknown" }
  | { kind: "elsewhere"; to: string }
  | { kind: "expired" }
  | { kind: "failed"; message: string };

export function AwayCheckPage() {
  const { t } = useTranslation("signin");
  usePageTitle(t("awayCheck.window"));
  const name = globalThis.location?.host ?? "";
  const [fragment] = useState(fromFragment);
  const [stage, setStage] = useState<Stage>(fragment ? { kind: "starting" } : { kind: "code" });
  const started = useRef(false);
  // Check again goes with what it was asked beside: the heading takes its focus.
  const refocus = useRef(false);
  useEffect(() => {
    if (refocus.current) document.querySelector<HTMLElement>("main h1")?.focus();
    if (stage.kind !== "starting" && stage.kind !== "running") refocus.current = false;
  }, [stage.kind]);
  const run = async (check: string, key: string | null) => {
    setStage({ kind: "starting" });
    let id: string;
    try {
      const answer = await call(api.POST("/api/v1/away-check/start", { body: { check } }));
      if (answer.result === "at_home") return setStage({ kind: "wifi" });
      // The check isn't used up, so it's tried again here with the same id or code.
      if (answer.result === "through_proxy" || answer.result === "proxy_silent")
        return setStage({
          kind: "hidden",
          silent: answer.result === "proxy_silent",
          again: () => {
            refocus.current = true;
            void run(check, key);
          },
        });
      if (answer.result === "taken_for_home") return setStage({ kind: "home", seen: answer.seen ?? null });
      id = answer.id ?? "";
    } catch (error) {
      if (error instanceof Failure && error.status === 404)
        return setStage(key ? { kind: "unknown" } : { kind: "code", error: t("awayCheck.codeUnknown") });
      const to = error instanceof Failure && error.status === 409 ? error.details.name : null;
      if (typeof to === "string") return setStage({ kind: "elsewhere", to });
      if (error instanceof Failure && error.status === 410) return setStage({ kind: "expired" });
      return setStage({ kind: "failed", message: error instanceof Error ? error.message : "" });
    }
    try {
      // Reached, and by whom: the signed answer, timed.
      const asked = nonce();
      const before = performance.now();
      const signedAnswer = await fetch(`/.well-known/away-check?nonce=${asked}`, { cache: "no-store" });
      const ms = Math.round(performance.now() - before);
      const body = signedAnswer.ok ? ((await signedAnswer.json()) as { address: string; signature: string }) : null;
      // Without a key (a typed code) there's nothing to tell the server by.
      const signed =
        body?.address === name ? await signedBy(key, body.address, asked, body.signature) : key ? false : null;
      setStage({ kind: "running", ms, signed, done: 0 });
      // The speed: 10 MB, timed from the first byte to the last.
      let mbps = 0;
      if (signed !== false) {
        const start = performance.now();
        const download = await fetch(`/api/v1/away-check/${encodeURIComponent(id)}/download`, { cache: "no-store" });
        if (!download.ok) return setStage({ kind: "failed", message: t("awayCheck.downloadFailed") });
        const reader = download.body?.getReader();
        let bytes = 0;
        let shown = 0;
        while (reader) {
          const { done, value } = await reader.read();
          if (done) break;
          bytes += value.byteLength;
          if (bytes - shown > 500_000) {
            shown = bytes;
            setStage({ kind: "running", ms, signed, done: bytes });
          }
        }
        // Cut short, it's no measure of speed.
        if (bytes < DOWNLOAD_BYTES) return setStage({ kind: "failed", message: t("awayCheck.downloadFailed") });
        const seconds = Math.max((performance.now() - start) / 1000, 0.001);
        mbps = (bytes * 8) / seconds / 1_000_000;
      }
      // Outside counts as away: Jellyfin apps' sign-in screen lists no one.
      let listed = 0;
      try {
        const users = await fetch("/Users/Public", { cache: "no-store", credentials: "omit" });
        if (users.ok) {
          const list: unknown = await users.json();
          listed = Array.isArray(list) ? list.length : 0;
        }
      } catch {
        listed = 0;
      }
      const result = await call(
        api.POST("/api/v1/away-check/{id}/report", {
          params: { path: { id } },
          body: { round_trip_ms: ms, mbps, signed, listed },
        }),
      );
      setStage({
        kind: "done",
        ms,
        signed,
        mbps: result.mbps ?? mbps,
        outcome: result.outcome,
        enough: result.enough_for ?? null,
      });
    } catch (error) {
      if (error instanceof Failure && error.status === 410) return setStage({ kind: "expired" });
      setStage({ kind: "failed", message: error instanceof Error ? error.message : "" });
    }
  };
  useEffect(() => {
    if (!fragment || started.current) return;
    started.current = true;
    void run(fragment.check, fragment.key);
  }, [fragment]);
  return (
    <main id="main" className="mx-auto flex min-h-window max-w-[30rem] flex-col px-4 pt-6 pb-12">
      <Logo className="h-auto w-[88px]" label="Bosh" />
      <Body stage={stage} name={name} onCode={(code) => void run(code, null)} />
    </main>
  );
}

function Body({ stage, name, onCode }: { stage: Stage; name: string; onCode: (code: string) => void }) {
  const { t } = useTranslation("signin");
  const words = { components: { mono, strong: <strong /> }, values: { name } };
  const s = "awayCheck.step.";
  const ok = (key: string, detail?: ReactNode): Step => ({ state: "ok", title: t(key as never), detail });
  const wait = (key: string): Step => ({ state: "wait", title: t(key as never) });
  const reached = (ms?: number) => ok(`${s}reached`, ms != null ? t(`${s}reachedIn`, { ms }) : undefined);
  const cert = ok(`${s}certificate`, <Trans t={t} i18nKey={`${s}certificateFor`} {...words} />);
  const server = (signed: boolean | null | undefined): Step =>
    signed === false
      ? {
          state: "bad",
          title: t(`${s}otherServer`),
          detail: `${t(`${s}otherServerMore`)}`,
        }
      : ok(`${s}server`, signed ? t(`${s}serverSigned`) : t(`${s}serverUnsigned`));
  const outside = ok(`${s}outside`, t(`${s}outsideMore`));
  switch (stage.kind) {
    case "code":
      return <CodeForm name={name} error={stage.error} onCode={onCode} />;
    case "starting":
      return (
        <>
          <Head title={<Trans t={t} i18nKey="awayCheck.checking" {...words} />} lede={t("awayCheck.keepOpen")} />
          <p className="mt-5 flex items-center gap-2 text-ink-soft" role="status">
            <Spinner />
            {t("awayCheck.starting")}
          </p>
        </>
      );
    case "running": {
      const done = stage.done ?? 0;
      const steps: Step[] = [
        reached(stage.ms),
        cert,
        stage.signed === undefined ? wait(`${s}server`) : server(stage.signed),
        stage.signed === false
          ? wait(`${s}speed`)
          : {
              state: "busy",
              title: t(`${s}speed`),
              detail: t(`${s}downloading`, { done: decimal(done / 1_000_000, 1) }),
              extra: (
                <progress
                  className="mt-1.5 h-1 w-full accent-primary"
                  max={DOWNLOAD_BYTES}
                  value={done}
                  aria-label={t(`${s}downloadLabel`)}
                />
              ),
            },
        wait(`${s}outside`),
      ];
      return (
        <>
          <Head title={<Trans t={t} i18nKey="awayCheck.checking" {...words} />} lede={t("awayCheck.keepOpen")} />
          <Steps steps={steps} live />
        </>
      );
    }
    case "done": {
      const speed: Step = {
        state: stage.outcome === "slow" ? "warn" : "ok",
        title: t(`${s}mbps`, { mbps: decimal(stage.mbps, 1) }),
        detail: stage.enough ? t(`awayCheck.enough.${stage.enough}`) : undefined,
      };
      if (stage.outcome === "other_server")
        return (
          <>
            <Head title={t("awayCheck.otherTitle")} />
            <Steps steps={[reached(stage.ms), cert, server(false)]} />
            <Result tone="bad">
              <p>
                <Trans t={t} i18nKey="awayCheck.otherMore" {...words} />
              </p>
            </Result>
          </>
        );
      if (stage.outcome === "taken_for_home") return <TakenForHome name={name} seen={null} />;
      const slow = stage.outcome === "slow";
      return (
        <>
          <Head title={<Trans t={t} i18nKey={slow ? "awayCheck.slowTitle" : "awayCheck.passed"} {...words} />} />
          <Steps steps={[reached(stage.ms), cert, server(stage.signed), speed, outside]} />
          <Result tone={slow ? "warn" : "ok"}>
            {slow ? (
              <p>{t("awayCheck.slowMore")}</p>
            ) : (
              <p>
                <strong>{t("awayCheck.allGood")}</strong> {t("awayCheck.useEverywhere")}
              </p>
            )}
          </Result>
          <p className="mt-3 text-sm text-muted">{t("awayCheck.sent")}</p>
        </>
      );
    }
    case "home":
      return <TakenForHome name={name} seen={stage.seen} />;
    case "wifi":
      return (
        <>
          <Head title={t("awayCheck.wifiTitle")} />
          <Result tone="warn">
            <p>{t("awayCheck.wifiMore")}</p>
            <p>
              <strong>{t("awayCheck.wifiDo")}</strong>
            </p>
          </Result>
        </>
      );
    case "hidden":
      return (
        <>
          <Head title={t("awayCheck.proxyTitle")} />
          <Result tone="warn" live>
            {!stage.silent && <p>{t("awayCheck.proxyMore")}</p>}
            <p>
              <strong>{t("awayCheck.proxyDo")}</strong>
            </p>
          </Result>
          <Button kind="primary" className="mt-5" onClick={stage.again}>
            {t("awayCheck.again")}
          </Button>
        </>
      );
    case "unknown":
      return (
        <>
          <Head title={t("awayCheck.unknownTitle")} />
          <Result tone="bad">
            <p>
              <Trans t={t} i18nKey="awayCheck.unknownMore" {...words} />
            </p>
          </Result>
        </>
      );
    case "elsewhere":
      return (
        <>
          <Head title={t("awayCheck.elsewhereTitle")} />
          <Result tone="warn">
            <p>
              <a href={`https://${stage.to}/away-check${globalThis.location?.hash ?? ""}`} className="font-semibold">
                <Trans t={t} i18nKey="awayCheck.elsewhereOpen" components={{ mono }} values={{ to: stage.to }} />
              </a>
            </p>
            {!globalThis.location?.hash && <p>{t("awayCheck.elsewhereCode")}</p>}
          </Result>
        </>
      );
    case "expired":
      return (
        <>
          <Head title={t("awayCheck.expiredTitle")} />
          <Result tone="warn">
            <p>{t("awayCheck.expiredMore")}</p>
          </Result>
        </>
      );
    case "failed":
      return (
        <>
          <Head title={t("awayCheck.failedTitle")} />
          <Result tone="bad">
            {stage.message && <p>{stage.message}</p>}
            <p>{t("awayCheck.failedMore")}</p>
          </Result>
        </>
      );
  }
}

function TakenForHome({ name, seen }: { name: string; seen: string | null }) {
  const { t } = useTranslation("signin");
  const words = { components: { mono, strong: <strong /> }, values: { name, seen } };
  const s = "awayCheck.step.";
  return (
    <>
      <Head title={<Trans t={t} i18nKey="awayCheck.homeTitle" {...words} />} />
      <Steps
        steps={[
          {
            state: "bad",
            title: t(`${s}outsideHome`),
            detail: seen ? <Trans t={t} i18nKey={`${s}outsideHomeMore`} {...words} /> : t(`${s}outsideHomeNoAddress`),
          },
        ]}
      />
      <Result tone="bad">
        <p>{t("awayCheck.homeMore")}</p>
      </Result>
      <p className="mt-3 text-sm text-muted">{t("awayCheck.sent")}</p>
    </>
  );
}

function CodeForm({ name, error, onCode }: { name: string; error?: string; onCode: (code: string) => void }) {
  const { t } = useTranslation("signin");
  const [code, setCode] = useState("");
  const [empty, setEmpty] = useState(false);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const typed = code.trim().toUpperCase();
    setEmpty(!typed);
    if (typed) onCode(typed);
  };
  return (
    <>
      <Head
        title={<Trans t={t} i18nKey="awayCheck.check" values={{ name }} components={{ mono }} />}
        lede={t("awayCheck.enterCode")}
      />
      <form noValidate onSubmit={submit} className="mt-5 flex flex-col gap-3">
        <Field
          label={t("awayCheck.code")}
          value={code}
          autoComplete="one-time-code"
          autoCapitalize="characters"
          spellCheck={false}
          error={empty ? t("awayCheck.emptyCode") : error}
          className="[&_input]:h-14 [&_input]:font-mono [&_input]:text-subheading! [&_input]:tracking-widest [&_input]:uppercase"
          onChange={(event) => setCode(event.target.value)}
        />
        <Button type="submit" kind="primary">
          {t("awayCheck.start")}
        </Button>
      </form>
    </>
  );
}

function Head({ title, lede }: { title: ReactNode; lede?: string }) {
  return (
    <>
      <h1 tabIndex={-1} className="mt-6 text-subheading font-semibold text-balance [overflow-wrap:anywhere]">
        {title}
      </h1>
      {lede && <p className="mt-2 text-pretty text-ink-soft">{lede}</p>}
    </>
  );
}

function Result({ tone, live, children }: { tone: "ok" | "warn" | "bad"; live?: boolean; children: ReactNode }) {
  return (
    <div
      role={live ? "status" : undefined}
      className={cx(
        "mt-5 flex flex-col gap-1.5 rounded-md px-4 py-3.5 text-pretty",
        tone === "ok" && "bg-tint-soft",
        tone === "warn" && "bg-caution-soft",
        tone === "bad" && "bg-danger-soft",
      )}
    >
      {children}
    </div>
  );
}

const STEP_ICON = { ok: "check", bad: "close", warn: "alert", busy: null, wait: "minus" } as const;

function Steps({ steps, live }: { steps: Step[]; live?: boolean }) {
  const { t } = useTranslation("signin");
  return (
    <ul className="mt-5 flex flex-col" role={live ? "status" : undefined}>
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
            </span>
            <span className={cx("flex min-w-0 flex-1 flex-col gap-0.5", step.state === "wait" && "text-muted")}>
              <strong className="font-medium">
                <span className="sr-only">{t(`awayCheck.state.${step.state}`)}: </span>
                {step.title}
              </strong>
              {step.detail && <small className="text-sm [overflow-wrap:anywhere] text-muted">{step.detail}</small>}
              {step.extra}
            </span>
          </li>
        );
      })}
    </ul>
  );
}
