// Adding a provider (DESIGN.md#settings--live-tv, "Add a provider"): the
// kind as three cards, then its form: Xtream's server and sign-in; an M3U
// playlist by address or by a file on the server; an HDHomeRun found on
// the network, or by its address. Test says what it found. A large lineup
// (live.md#a-large-lineup) adds a second step, choosing what to bring in.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useRef, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams } from "react-router";
import { api, call, Failure } from "../api";
import { count } from "../format";
import { lookForLineup } from "../shell/liveEntry";
import { AreaHead, fieldError } from "../settings/common";
import { connectionsQuery } from "../settings/tmdb";
import {
  Button,
  buttonClass,
  cx,
  Field,
  Icon,
  Notice,
  NumberStepper,
  Problem,
  Spinner,
  Segmented,
  useErrorFocus,
} from "../ui";
import {
  discoverQuery,
  factsLine,
  isKind,
  isLarge,
  KINDS,
  LARGE,
  lineupOf,
  liveKey,
  type Fact,
  type Kind,
} from "./data";
import { OpenProblem } from "./OpenProblem";
import { kindIcon, Steps } from "./parts";

type Source = "address" | "file";

/** Why a tuner didn't open, where it's its address that's wrong: nothing, or something else, is there. */
const OF_ADDRESS = ["live.address_not_web", "name_not_found", "cant_connect", "hdhomerun.not_a_tuner"];
const ofAddress = (error: unknown) => error instanceof Failure && !!error.reason && OF_ADDRESS.includes(error.reason);

export function AddProvider() {
  const { t } = useTranslation("live");
  const params = useParams();
  const navigate = useNavigate();
  const client = useQueryClient();
  const kind: Kind = isKind(params.kind) ? params.kind : "xtream";
  const [fields, setFields] = useState<Record<string, string>>({});
  const [source, setSource] = useState<Source>("address");
  const [limit, setLimit] = useState(1);
  const [tuner, setTuner] = useState<string | null>(null);
  // The address's part: opened or folded by hand, or shown by the page, where none is found or it's asked for.
  const [part, setPart] = useState<"opened" | "folded" | "shown" | null>(null);
  const [missing, setMissing] = useState<string[]>([]);
  const connections = useQuery(connectionsQuery);
  const found = useQuery({ ...discoverQuery, enabled: kind === "hdhomerun" });
  const added = new Set(
    (connections.data?.items ?? [])
      .filter((c) => c.integration === "hdhomerun")
      .map((c) => String((c.config as Record<string, unknown>).device_id ?? "")),
  );
  const tuners = found.data?.items ?? [];
  const free = tuners.filter((x) => !added.has(x.device_id));
  // The first one not yet added is picked to start with, and stays it, though a later search lists them in another order.
  const first = useRef<string | null>(null);
  const chosenTuner =
    free.find((x) => x.device_id === tuner) ??
    (tuner === null ? (free.find((x) => x.device_id === first.current) ?? free[0] ?? null) : null);
  if (tuner === null && chosenTuner) first.current = chosenTuner.device_id;
  const picked = kind === "hdhomerun" && part !== "opened" ? chosenTuner : null;
  // Added or tested with no tuner to choose: its address is asked for, unless one is found since.
  const asked = missing.includes("address");
  const noneFound = found.data !== undefined && tuners.length === 0;
  const unfolded = asked || part === "opened" || part === "shown" || (part === null && noneFound);
  const set = (name: string, value: string) => {
    setFields({ ...fields, [name]: value });
    setMissing(missing.filter((m) => m !== name));
    test.reset();
    // What it was refused for is being put right.
    if (fieldError(add.error, name) || (name === "address" && ofAddress(add.error))) add.reset();
  };
  const settings = (): Record<string, string> | null => {
    const v = (name: string) => (fields[name] ?? "").trim();
    const need = (names: string[]) => {
      const empty = names.filter((n) => !v(n));
      setMissing(empty);
      return empty.length === 0;
    };
    switch (kind) {
      case "xtream":
        return need(["server", "username", "password"])
          ? { server: v("server"), username: v("username"), password: v("password") }
          : null;
      case "m3u":
        return need([source]) ? { [source]: v(source) } : null;
      case "hdhomerun":
        if (picked) return { address: picked.address, device_id: picked.device_id };
        return need(["address"]) ? { address: v("address") } : null;
    }
  };
  const pickedNow = useRef(picked);
  pickedNow.current = picked;
  // An address that's refused is shown, though it was folded away since it was typed, unless a tuner is chosen by then.
  const showRefused = (error: Error, sent: Record<string, string>) => {
    if (ofAddress(error) && !sent.device_id && !pickedNow.current) setPart("opened");
  };
  const test = useMutation({
    mutationFn: (body: Record<string, string>) =>
      call(
        api.POST("/api/v1/live/providers/test", {
          body: { integration: kind, settings: body as Record<string, never> },
        }),
      ),
  });
  const tested = test.data ? lineupOf(test.data.facts as Fact[]) : null;
  const large = tested ? isLarge(tested.channels, tested.groups) : false;
  const add = useMutation({
    // One call: a limit set after would leave it added on its own if it failed.
    mutationFn: (body: Record<string, string>) =>
      call(
        api.POST("/api/v1/live/providers", {
          body: {
            integration: kind,
            name: (fields.name ?? "").trim() || null,
            settings: body as Record<string, never>,
            connection_limit: kind === "m3u" ? limit : undefined,
          },
        }),
      ),
    onSuccess: () => {
      lookForLineup();
      void client.invalidateQueries({ queryKey: liveKey });
      void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
    },
  });
  const [form, toError] = useErrorFocus(add);
  // Each has its own: one may be sent while the other is asking.
  const [tests] = useErrorFocus(test);
  const incomplete = () => {
    // What a test refused marks its field too.
    if (test.error) test.reset();
    toError();
  };
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const body = settings();
    if (!body) return incomplete();
    if (add.isPending) return;
    if (test.isError) test.reset();
    add.mutate(body, {
      // Not once the page has been left, or another kind chosen.
      onError: showRefused,
      onSuccess: ({ provider: p }) => {
        if (p.choosing || isLarge(p.channels, p.groups)) {
          navigate(`/settings/live-tv/providers/${p.id}/choose`, { state: { added: true } });
        } else {
          navigate("/settings/live-tv", { state: { flash: t("add.added", { name: p.name }) } });
        }
      },
    });
  };
  const runTest = () => {
    const body = settings();
    if (!body) return incomplete();
    if (add.isError) add.reset();
    test.mutate(body, { onError: showRefused });
  };
  const kindChange = (next: Kind) => {
    setFields({});
    setMissing([]);
    test.reset();
    add.reset();
    navigate(`/settings/live-tv/providers/new/${next}`, { replace: true });
  };
  const missingWords = (name: string) =>
    missing.includes(name) && !picked ? t("add.needed") : fieldError(add.error ?? test.error, name);
  // A tuner's address as it was sent is the one refused: marked, and described by why, said below.
  const last = add.isError ? add : test;
  const refusedAddress =
    !picked &&
    ofAddress(last.error) &&
    !last.variables?.device_id &&
    last.variables?.address === (fields.address ?? "").trim();
  const whyId = useId();
  const big = large && !add.isPending;
  return (
    <div className="flex flex-col gap-section">
      <AreaHead
        area="live-tv"
        title={t("add.title")}
        back={{ to: "/settings/live-tv", label: t("area") }}
        line={t("add.line", { channels: count(LARGE.channels), groups: count(LARGE.groups) })}
      />
      {large && <Steps steps={[t("add.steps.connect"), t("add.steps.choose")]} at={0} />}
      <form
        ref={(shown) => {
          form.current = shown;
          tests.current = shown;
        }}
        onSubmit={submit}
        noValidate
        className="flex max-w-[44rem] flex-col gap-6"
      >
        <fieldset className="flex flex-col gap-2">
          <legend className="mb-2 text-sm font-semibold text-ink-soft">{t("add.kind")}</legend>
          <div className="grid gap-3 sm:grid-cols-3">
            {KINDS.map((k) => (
              <label
                key={k}
                className={cx(
                  "relative flex cursor-pointer flex-col gap-1.5 rounded-lg border p-4 has-[:focus-visible]:outline-3 has-[:focus-visible]:outline-offset-2 has-[:focus-visible]:outline-focus",
                  k === kind ? "border-primary bg-tint-soft" : "border-line bg-raised hover:bg-well",
                )}
              >
                <input
                  type="radio"
                  name="live-kind"
                  value={k}
                  checked={k === kind}
                  onChange={() => kindChange(k)}
                  className="sr-only"
                />
                <Icon
                  name={kindIcon(k)}
                  className={cx("size-6", k === kind ? "text-primary-strong" : "text-ink-soft")}
                />
                <strong className="text-md font-semibold">{t(`kinds.${k}.name`)}</strong>
                <small className="text-sm text-ink-soft">{t(`kinds.${k}.line`)}</small>
              </label>
            ))}
          </div>
        </fieldset>
        {kind !== "hdhomerun" && (
          <Field
            label={t("add.name")}
            required={false}
            value={fields.name ?? ""}
            placeholder={t(`add.namePlaceholder.${kind}`)}
            onChange={(e) => set("name", e.target.value)}
            hint={t("add.nameHint")}
            error={fieldError(add.error, "name")}
            autoComplete="off"
          />
        )}
        {kind === "xtream" && (
          <>
            <Field
              label={t("providers.form.xtream.server")}
              value={fields.server ?? ""}
              onChange={(e) => set("server", e.target.value)}
              placeholder={t("add.serverPlaceholder")}
              error={missingWords("server")}
              spellCheck={false}
              autoCapitalize="none"
              autoComplete="off"
              inputMode="url"
              className="[&_input]:font-mono"
            />
            <div className="grid gap-4 sm:grid-cols-2">
              <Field
                label={t("providers.form.xtream.username")}
                value={fields.username ?? ""}
                onChange={(e) => set("username", e.target.value)}
                error={missingWords("username")}
                spellCheck={false}
                autoCapitalize="none"
                autoComplete="off"
              />
              <Field
                label={t("providers.form.xtream.password")}
                type="password"
                value={fields.password ?? ""}
                onChange={(e) => set("password", e.target.value)}
                error={missingWords("password")}
                autoComplete="off"
              />
            </div>
            <p className="text-sm text-muted">{t("add.secrets")}</p>
          </>
        )}
        {kind === "m3u" && (
          <>
            <Segmented<Source>
              legend={t("add.playlist")}
              value={source}
              onChange={(next) => {
                setSource(next);
                setMissing([]);
                test.reset();
              }}
              choices={[
                { value: "address", label: t("add.byAddress") },
                { value: "file", label: t("add.byFile") },
              ]}
            />
            {source === "address" ? (
              <Field
                label={t("providers.form.m3u.address")}
                value={fields.address ?? ""}
                onChange={(e) => set("address", e.target.value)}
                placeholder={t("add.addressPlaceholder")}
                hint={t("add.addressSecret")}
                error={missingWords("address")}
                spellCheck={false}
                autoCapitalize="none"
                autoComplete="off"
                inputMode="url"
                className="[&_input]:font-mono"
              />
            ) : (
              <Field
                label={t("add.file")}
                value={fields.file ?? ""}
                onChange={(e) => set("file", e.target.value)}
                placeholder={t("add.filePlaceholder")}
                hint={t("add.fileHint")}
                error={missingWords("file")}
                spellCheck={false}
                autoCapitalize="none"
                autoComplete="off"
                className="[&_input]:font-mono"
              />
            )}
            <NumberStepper
              label={t("providers.form.limit")}
              value={limit}
              min={1}
              max={1000}
              onChange={setLimit}
              hint={t("providers.form.limitM3u")}
            />
          </>
        )}
        {kind === "hdhomerun" && (
          <>
            <div aria-live="polite" className="flex flex-col gap-2">
              {found.isPending && (
                <p className="flex items-center gap-2 text-base text-ink-soft">
                  <Spinner />
                  {t("add.looking")}
                </p>
              )}
              {found.error && <Problem error={found.error} retry={() => void found.refetch()} />}
              {found.data && tuners.length === 0 && <p className="text-base text-ink-soft">{t("add.noneFound")}</p>}
              {tuners.length > 0 && (
                <fieldset className="flex flex-col gap-1">
                  <legend className="mb-1.5 text-sm font-semibold text-ink-soft">{t("add.found")}</legend>
                  {tuners.map((x) => {
                    const already = added.has(x.device_id);
                    return (
                      <label
                        key={x.device_id}
                        className={cx(
                          "flex min-h-11 items-start gap-3 py-1.5",
                          already ? "cursor-default opacity-60" : "cursor-pointer",
                        )}
                      >
                        <input
                          type="radio"
                          name="live-tuner"
                          disabled={already}
                          checked={!already && picked?.device_id === x.device_id}
                          onChange={() => {
                            setTuner(x.device_id);
                            setPart(null);
                            setMissing([]);
                            test.reset();
                            if (ofAddress(add.error)) add.reset();
                          }}
                          className="mt-1 size-4 accent-primary"
                        />
                        <span className="flex flex-col">
                          <span className="text-md">{t("add.tuner", { id: x.device_id })}</span>
                          <small className="text-sm text-muted">
                            {[
                              x.address,
                              x.tuners ? t("add.tuners", { count: x.tuners }) : null,
                              already ? t("add.already") : null,
                            ]
                              .filter(Boolean)
                              .join(" · ")}
                          </small>
                        </span>
                      </label>
                    );
                  })}
                </fieldset>
              )}
            </div>
            <details
              open={unfolded}
              onToggle={(e) => {
                const { open } = e.currentTarget as HTMLDetailsElement;
                if (open === unfolded) {
                  // The page's own doing: left as it is, and a tuner found is still the one chosen, until an address is typed.
                  if (open && part === null) setPart("shown");
                  return;
                }
                setMissing([]);
                setPart(open ? "opened" : "folded");
                // By hand, with no tuner to go back to: one found later isn't chosen for them.
                if (!chosenTuner) setTuner("");
              }}
              className="flex flex-col gap-3"
            >
              <summary className="min-h-11 cursor-pointer content-center text-base font-semibold text-primary-strong">
                {t("add.notListed")}
              </summary>
              <Field
                label={t("providers.form.hdhomerun.address")}
                value={fields.address ?? ""}
                onChange={(e) => {
                  setPart("opened");
                  set("address", e.target.value);
                }}
                placeholder={t("add.tunerPlaceholder")}
                hint={t("add.tunerHint")}
                error={missingWords("address")}
                invalid={refusedAddress}
                describedBy={refusedAddress ? whyId : undefined}
                spellCheck={false}
                autoCapitalize="none"
                autoComplete="off"
                className="mt-3 [&_input]:font-mono"
              />
            </details>
          </>
        )}
        <div aria-live="polite" id={add.isError ? undefined : whyId}>
          {test.isPending && (
            <p className="flex items-center gap-2 text-base text-ink-soft">
              <Spinner />
              {t(kind === "hdhomerun" ? "add.testingTuner" : "add.testingList")}
            </p>
          )}
          {test.data && (
            <Notice tone="good" title={factsLine(test.data.facts as Fact[]) || t("providers.testedOk")} live={false}>
              {large && t("add.large")}
            </Notice>
          )}
          {test.error != null && <OpenProblem error={test.error} alert={false} />}
        </div>
        {add.error != null && !fieldError(add.error, "name") && (
          <div id={whyId}>
            <OpenProblem error={add.error} />
          </div>
        )}
        <div className="flex flex-wrap items-center gap-3">
          <Button kind="secondary" icon="check" busy={test.isPending && t("providers.testing")} onClick={runTest}>
            {t("providers.test")}
          </Button>
          <Button type="submit" kind="primary" busy={add.isPending && t("add.adding")}>
            {big ? t("add.next") : t(kind === "hdhomerun" ? "add.addTuner" : "add.add")}
          </Button>
          <Link className={buttonClass("quiet")} to="/settings/live-tv">
            {t("cancel")}
          </Link>
        </div>
      </form>
    </div>
  );
}
