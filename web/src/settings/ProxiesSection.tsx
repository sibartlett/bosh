// Settings → Network → Reverse proxies (DESIGN.md#reverse-proxies,
// specs/remote.md#named-proxies): the proxies whose forwarded headers Bosh
// believes, each with its last request; how this browser's own request is
// seen; a proxy Bosh noticed and doesn't trust, to trust; and, for the
// owner, adding and removing. The server refuses what would trust too many
// and asks again for an address on the internet. Read-only when the server's
// configuration sets the list, and for other administrators.
import { useMutation, useQuery, useQueryClient, type QueryClient } from "@tanstack/react-query";
import { useRef, useState, type FormEvent, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call, Failure } from "../api";
import { andList, count, date } from "../format";
import { t as translate } from "../i18n";
import type { components } from "../schema";
import { AskFirst, Button, Field, Icon, Notice, Problem, Skeleton } from "../ui";
import { aboutFields, asError, fieldError, Section, useSay } from "./common";

type Proxies = components["schemas"]["TrustedProxies"];
type Proxy = components["schemas"]["TrustedProxy"];
type Place = components["schemas"]["ProxyPlace"];
type Address = components["schemas"]["ProxyAddress"];

export const proxiesQuery = {
  queryKey: ["settings", "network", "proxies"],
  queryFn: () => call(api.GET("/api/v1/network/proxies")),
};

/** The config file's key and name, and the environment variable and flag: the same in every language. */
const KEY = "trusted_proxies";
const FILE = "bosh.toml";
const VARIABLE = "BOSH_TRUSTED_PROXIES";
const FLAG = "--trusted-proxies";

const mono = (text: string) => <code className="font-mono">{text}</code>;

/** What names each place the list can be set, for the lines that point there. */
const SOURCE = {
  file: { file: mono(FILE), key: mono(KEY) },
  environment: { key: mono(VARIABLE) },
  flag: { key: mono(FLAG) },
};

/** How long ago a time was, in a few words: "just now", "3 minutes ago", "on Dec 9". */
function ago(at: number, now = Date.now()): string {
  const minutes = Math.floor((now - at) / 60_000);
  if (minutes < 1) return translate("settings:network.proxies.justNow");
  if (minutes < 60) return translate("settings:network.proxies.minutesAgo", { count: minutes });
  if (minutes < 24 * 60) return translate("settings:network.proxies.hoursAgo", { count: Math.floor(minutes / 60) });
  return translate("settings:network.proxies.on", { date: date(at, { month: "short", day: "numeric" }) });
}

/** What an entry is: its place, and a network's size. */
function what(proxy: Proxy): string {
  const place = translate(`settings:network.proxies.place.${proxy.place}`);
  if (proxy.prefix == null) return place;
  if (proxy.ipv6) return translate("settings:network.proxies.prefix", { place, prefix: proxy.prefix });
  const addresses = 2 ** (32 - proxy.prefix);
  return addresses >= 1_000_000
    ? translate("settings:network.proxies.millions", { place, shown: count(Math.round(addresses / 1_000_000)) })
    : translate("settings:network.proxies.addresses", { place, count: addresses, shown: count(addresses) });
}

const placeIn = (place: Place) => translate(`settings:network.proxies.placeIn.${place}`);

/** The networks on the internet a refusal named, from its details. */
function onTheInternet(error: unknown): string[] | null {
  if (!(error instanceof Failure) || error.code !== "on_the_internet") return null;
  const networks = error.details.networks;
  return Array.isArray(networks) ? networks.filter((n): n is string => typeof n === "string") : [];
}

/** Network's queries again: a confirmation either Try again asks for is
 * what both were waiting on. */
export function retryNetwork(client: QueryClient) {
  return client.refetchQueries({ queryKey: ["settings", "network"], type: "active" });
}

export function ProxiesSection() {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const list = useQuery(proxiesQuery);
  const [saved, setSaved] = useState(false);
  return (
    <Section id="reverse-proxies" title={t("network.proxies.title")} saved={saved}>
      <p className="text-base text-ink-soft">{t("network.proxies.line")}</p>
      {list.error && <Problem error={list.error} retry={() => void retryNetwork(client)} />}
      {list.isPending && <Skeleton className="h-24 w-full" />}
      {list.data && <Body proxies={list.data} setSaved={setSaved} />}
    </Section>
  );
}

function Body({ proxies, setSaved }: { proxies: Proxies; setSaved: (saved: boolean) => void }) {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const say = useSay();
  const [typed, setTyped] = useState("");
  const [empty, setEmpty] = useState(false);
  // Networks on the internet the server asked to confirm, and what was sent.
  const [asking, setAsking] = useState<{ add: string; networks: string[] } | null>(null);
  const [stopping, setStopping] = useState<Proxy | null>(null);
  const field = useRef<HTMLInputElement>(null);
  const add = useMutation({
    mutationFn: (sent: { add: string; internet: boolean; from: "field" | "suggestion" }) =>
      call(api.POST("/api/v1/network/proxies", { body: { add: sent.add, internet: sent.internet } })),
    onMutate: () => setSaved(false),
    onSuccess: (answer, sent) => {
      const before = new Set(proxies.proxies.map((p) => p.network));
      const added = answer.proxies.map((p) => p.network).filter((n) => !before.has(n));
      client.setQueryData(proxiesQuery.queryKey, answer);
      setAsking(null);
      setSaved(true);
      if (sent.from === "field") setTyped("");
      say(
        t(added.length > 1 ? "network.proxies.trustedSeveral" : "network.proxies.trusted", {
          networks: andList(added),
        }),
      );
      // The Trust button goes with the suggestion: focus stays in the section.
      if (sent.from === "suggestion") field.current?.focus();
    },
    onError: (error, sent) => {
      const networks = onTheInternet(error);
      if (networks) setAsking({ add: sent.add, networks });
    },
  });
  const remove = useMutation({
    mutationFn: (proxy: Proxy) =>
      call(api.DELETE("/api/v1/network/proxies", { params: { query: { network: proxy.network } } })),
    onMutate: () => setSaved(false),
    onSuccess: (answer, proxy) => {
      client.setQueryData(proxiesQuery.queryKey, answer);
      setStopping(null);
      setSaved(true);
      say(t("network.proxies.removed", { network: proxy.network }));
      field.current?.focus();
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const text = typed.trim();
    setEmpty(!text);
    if (text && !add.isPending) add.mutate({ add: text, internet: false, from: "field" });
  };
  const fieldSent = add.variables?.from === "field";
  const error = empty ? t("network.proxies.empty") : fieldSent && !asking ? fieldError(add.error, "add") : undefined;
  // A reason the suggestion's Trust was refused has no field to sit beside.
  const suggestionRefused = fieldSent || asking ? undefined : fieldError(add.error, "add");
  const otherFailure = suggestionRefused
    ? new Error(suggestionRefused)
    : add.error != null && !asking && !aboutFields(add.error) && !onTheInternet(add.error)
      ? asError(add.error)
      : null;
  const askingRemove = (proxy: Proxy) => (proxy.last_request != null ? setStopping(proxy) : remove.mutate(proxy));
  return (
    <div className="flex flex-col gap-4">
      {proxies.proxies.length > 0 ? (
        <ul
          aria-label={t("network.proxies.listLabel")}
          className="flex flex-col divide-y divide-line border-y border-line"
        >
          {proxies.proxies.map((proxy) => (
            <Row key={proxy.network} proxy={proxy} removable={proxies.changes} onRemove={() => askingRemove(proxy)} />
          ))}
        </ul>
      ) : (
        <p className="text-sm text-pretty text-muted">{t("network.proxies.none")}</p>
      )}
      {remove.error != null && !stopping && <Problem error={asError(remove.error)} />}
      {proxies.you && <You you={proxies.you} />}
      {proxies.suggested && (
        <Suggestion
          proxies={proxies}
          suggested={proxies.suggested}
          busy={add.isPending && add.variables?.from === "suggestion"}
          onTrust={(address) => add.mutate({ add: address, internet: false, from: "suggestion" })}
        />
      )}
      <Locked proxies={proxies} />
      {proxies.changes && (
        <form onSubmit={submit} noValidate data-nav-row="" className="flex max-w-[36rem] flex-wrap items-end gap-3">
          <Field
            ref={field}
            label={t("network.proxies.field")}
            value={typed}
            autoComplete="off"
            spellCheck={false}
            autoCapitalize="none"
            inputMode="url"
            className="min-w-[14rem] flex-1 [&_input]:font-mono"
            error={error}
            hint={t("network.proxies.hint")}
            onChange={(event) => setTyped(event.target.value)}
          />
          <Button type="submit" kind="secondary" busy={add.isPending && fieldSent && t("network.proxies.adding")}>
            {t("network.proxies.add")}
          </Button>
        </form>
      )}
      {otherFailure && <Problem error={otherFailure} />}
      {asking && (
        <AskFirst
          {...internetAsk(asking.networks)}
          kind="primary"
          busy={add.isPending && t("network.proxies.adding")}
          error={add.variables?.internet ? add.error : undefined}
          onConfirm={() => add.mutate({ add: asking.add, internet: true, from: add.variables?.from ?? "field" })}
          onCancel={() => {
            setAsking(null);
            add.reset();
          }}
        >
          <p>{t("network.proxies.internet.why")}</p>
          <p>{t("network.proxies.internet.only", { count: asking.networks.length })}</p>
        </AskFirst>
      )}
      {stopping && (
        <AskFirst
          title={t("network.proxies.stop.title", { network: stopping.network })}
          confirm={t("network.proxies.stop.confirm", { network: stopping.network })}
          busy={remove.isPending && t("network.proxies.removing")}
          error={remove.error}
          onConfirm={() => remove.mutate(stopping)}
          onCancel={() => {
            setStopping(null);
            remove.reset();
          }}
        >
          <p>
            {t("network.proxies.stop.more", {
              when: ago(stopping.last_request!),
              network: stopping.network,
              place: placeIn(stopping.place),
            })}
          </p>
        </AskFirst>
      )}
    </div>
  );
}

/** The second confirmation's title and button, for one or several public networks. */
function internetAsk(networks: string[]): { title: string; confirm: string } {
  const first = networks[0] ?? "";
  if (networks.length === 1)
    return {
      title: translate(
        first.includes("/")
          ? "settings:network.proxies.internet.titleNetwork"
          : "settings:network.proxies.internet.titleAddress",
        { network: first },
      ),
      confirm: translate("settings:network.proxies.internet.confirm", { network: first }),
    };
  const count = networks.length;
  return networks.some((n) => n.includes("/"))
    ? {
        title: translate("settings:network.proxies.internet.titleNetworks", { count }),
        confirm: translate("settings:network.proxies.internet.confirmNetworks", { count }),
      }
    : {
        title: translate("settings:network.proxies.internet.titleAddresses", { count }),
        confirm: translate("settings:network.proxies.internet.confirmAddresses", { count }),
      };
}

function Row({ proxy, removable, onRemove }: { proxy: Proxy; removable: boolean; onRemove: () => void }) {
  const { t } = useTranslation("settings");
  const kind = what(proxy);
  const last =
    proxy.last_request != null
      ? t("network.proxies.lastRequest", { when: ago(proxy.last_request) })
      : t("network.proxies.noRequests");
  const confirmed = proxy.confirmed;
  const on = confirmed ? date(confirmed.at, { month: "short", day: "numeric" }) : "";
  return (
    <li className="flex min-h-14 items-center gap-3 py-2">
      <span className="flex min-w-0 flex-1 flex-col gap-0.5 wide:flex-row wide:flex-wrap wide:items-baseline wide:gap-x-4">
        <span className="font-mono text-base break-all text-ink wide:w-52 wide:flex-none">{proxy.network}</span>
        <span className="text-sm text-muted">
          {confirmed ? (
            <span className="inline-flex items-baseline gap-1 text-caution">
              <Icon name="alert" className="size-3.5 flex-none self-center" />
              {confirmed.by
                ? t("network.proxies.confirmed", { what: kind, name: confirmed.by, date: on })
                : t("network.proxies.confirmedNoName", { what: kind, date: on })}
            </span>
          ) : (
            kind
          )}
          {" · "}
          {last}
        </span>
      </span>
      {removable && (
        <Button
          kind="quiet"
          aria-label={t("network.proxies.removeNamed", { network: proxy.network })}
          onClick={onRemove}
        >
          {t("network.proxies.remove")}
        </Button>
      )}
    </li>
  );
}

function You({ you }: { you: NonNullable<Proxies["you"]> }) {
  const { t } = useTranslation("settings");
  const address = mono(you.client.address);
  return (
    <p className="text-sm text-pretty text-ink-soft">
      {you.through ? (
        <Trans
          t={t}
          i18nKey="network.proxies.youThrough"
          values={{ place: placeIn(you.client.place), proxyPlace: placeIn(you.through.place) }}
          components={{ address, proxy: mono(you.through.address) }}
        />
      ) : (
        <Trans
          t={t}
          i18nKey="network.proxies.you"
          values={{ place: placeIn(you.client.place) }}
          components={{ address }}
        />
      )}
    </p>
  );
}

function Suggestion(props: {
  proxies: Proxies;
  suggested: Address;
  busy: boolean;
  onTrust: (address: string) => void;
}) {
  const { t } = useTranslation("settings");
  const { proxies, suggested } = props;
  let more: ReactNode;
  let action: ReactNode = null;
  if (proxies.set_by) {
    const where = {
      file: <Trans t={t} i18nKey="network.proxies.addToFile" components={SOURCE.file} />,
      environment: <Trans t={t} i18nKey="network.proxies.addToEnvironment" components={SOURCE.environment} />,
      flag: <Trans t={t} i18nKey="network.proxies.addToFlag" components={SOURCE.flag} />,
    };
    more = where[proxies.set_by];
  } else if (!proxies.changes) {
    more = proxies.owner
      ? t("network.proxies.ownerTrusts", { owner: proxies.owner })
      : t("network.proxies.theOwnerTrusts");
  } else {
    more = t("network.proxies.trustIt");
    action = (
      <Button
        kind="secondary"
        busy={props.busy && t("network.proxies.adding")}
        onClick={() => props.onTrust(suggested.address)}
      >
        {t("network.proxies.trust", { address: suggested.address })}
      </Button>
    );
  }
  return (
    <Notice
      tone="question"
      icon="proxy"
      live={false}
      title={
        <Trans
          t={t}
          i18nKey="network.proxies.suggest"
          values={{ place: placeIn(suggested.place) }}
          components={{ address: mono(suggested.address) }}
        />
      }
      action={action}
    >
      <p>{more}</p>
    </Notice>
  );
}

function Locked({ proxies }: { proxies: Proxies }) {
  const { t } = useTranslation("settings");
  let line: ReactNode = null;
  if (proxies.set_by === "file") line = <Trans t={t} i18nKey="network.proxies.setByFile" components={SOURCE.file} />;
  else if (proxies.set_by === "environment")
    line = <Trans t={t} i18nKey="network.proxies.setByEnvironment" components={SOURCE.environment} />;
  else if (proxies.set_by === "flag")
    line = <Trans t={t} i18nKey="network.proxies.setByFlag" components={SOURCE.flag} />;
  else if (!proxies.changes)
    line = proxies.owner
      ? t("network.proxies.ownerOnly", { owner: proxies.owner })
      : t("network.proxies.ownerOnlyNoName");
  if (!line) return null;
  return (
    <p className="flex items-start gap-2 text-sm text-muted">
      <Icon name="lock" className="mt-0.5 size-4 flex-none" />
      <span>{line}</span>
    </p>
  );
}
