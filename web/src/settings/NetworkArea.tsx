// Settings → Network: first Bosh's address (address/AddressSummary.tsx),
// then the reverse proxies Bosh believes
// (ProxiesSection.tsx), as they decide every address the rest sees; then, of
// it what casting needs (specs/casting.md): the
// casting switch, with why devices can't be reached where the server sees
// it; devices added by address, for networks mDNS doesn't cross; and the
// server's AirPlay pairings, each with Forget; and places for addresses
// (PlacesSection.tsx).
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import { date } from "../format";
import type { components } from "../schema";
import { AskFirst, Badge, Button, Field, Notice, Problem, Skeleton, Switch, useErrorFocus } from "../ui";
import { AddressSummary } from "./address/AddressSummary";
import { PlacesSection } from "./PlacesSection";
import { ProxiesSection, retryNetwork } from "./ProxiesSection";
import { AreaHead, asError, fieldError, Section, useSaving, useSay } from "./common";

/** Bosh's option to listen on the network, as it takes it: the same in every language. */
const LISTEN = "--listen 0.0.0.0:2674";
/** Docker Compose's setting for the host's network: the same in every language. */
const HOST_NETWORK = "network_mode: host";

type Status = components["schemas"]["NetworkStatus"];
type Added = components["schemas"]["AddedDevice"];
type Pairing = components["schemas"]["AirPlayPairing"];

export const networkQuery = {
  queryKey: ["settings", "network"],
  queryFn: () => call(api.GET("/api/v1/network/settings")),
};
const devicesQuery = {
  queryKey: ["settings", "network", "devices"],
  queryFn: () => call(api.GET("/api/v1/network/devices")),
};
const pairingsQuery = {
  queryKey: ["settings", "network", "pairings"],
  queryFn: () => call(api.GET("/api/v1/network/airplay-pairings")),
};

export function NetworkArea() {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const status = useQuery(networkQuery);
  return (
    <div className="flex flex-col gap-section" aria-busy={status.isPending || undefined}>
      <AreaHead area="network" line={t("network.line")} />
      <AddressSummary />
      {/* Its own: it doesn't wait on casting's status. */}
      <ProxiesSection />
      {status.error && <Problem error={status.error} retry={() => void retryNetwork(client)} />}
      {status.isPending && <Skeleton className="h-48 w-full max-w-[44rem]" />}
      {status.data && (
        <>
          <Casting status={status.data} />
          <AddedDevices />
          <Pairings />
          <PlacesSection />
        </>
      )}
    </div>
  );
}

function Casting({ status }: { status: Status }) {
  const client = useQueryClient();
  const { t } = useTranslation("settings");
  const save = useSaving({
    mutationFn: (casting: boolean) => call(api.PATCH("/api/v1/network/settings", { body: { casting } })),
    said: (answer) => {
      client.setQueryData(networkQuery.queryKey, answer);
      return answer.casting ? t("network.castingOn") : t("network.castingOff");
    },
  });
  return (
    <Section id="casting" title={t("network.casting")} saved={save.saved}>
      <Switch
        label={t("network.castLabel")}
        checked={status.casting}
        hint={status.casting ? t("network.castOnHint") : t("network.castOffHint")}
        onChange={(on) => save.mutate(on)}
      />
      {save.error != null && <Problem error={asError(save.error)} />}
      <CastingNotices status={status} />
      <p className="text-sm text-muted">{t("network.whoCasts")}</p>
    </Section>
  );
}

/** Why devices on the network can't reach the server, where it sees why: here, and in setup's Playback step. */
export function CastingNotices({ status }: { status: Status }) {
  const { t } = useTranslation("settings");
  return (
    <>
      {!status.reachable && (
        <Notice tone="problem" title={t("network.unreachable")}>
          <p>
            <Trans
              t={t}
              i18nKey="network.unreachableMore"
              components={{ listen: <code className="font-mono">{LISTEN}</code> }}
            />
          </p>
        </Notice>
      )}
      {status.docker_bridge && (
        <Notice tone="trouble" title={t("network.bridge")}>
          <p>
            <Trans
              t={t}
              i18nKey="network.bridgeMore"
              components={{ host: <code className="font-mono">{HOST_NETWORK}</code> }}
            />
          </p>
        </Notice>
      )}
    </>
  );
}

function AddedDevices() {
  const client = useQueryClient();
  const { t } = useTranslation("settings");
  const say = useSay();
  const devices = useQuery(devicesQuery);
  const [typed, setTyped] = useState("");
  const [empty, setEmpty] = useState(false);
  const [forgetting, setForgetting] = useState<Added | null>(null);
  const add = useMutation({
    mutationFn: (address: string) => call(api.POST("/api/v1/network/devices", { body: { address } })),
    onSuccess: (device) => {
      void client.invalidateQueries({ queryKey: devicesQuery.queryKey });
      setTyped("");
      say(t("network.added", { name: device.name }));
    },
  });
  const forget = useMutation({
    mutationFn: (device: Added) =>
      call(api.DELETE("/api/v1/network/devices/{id}", { params: { path: { id: device.id } } })),
    onSuccess: (_answer, device) => {
      client.setQueryData(devicesQuery.queryKey, (list: Added[] | undefined) =>
        list?.filter((d) => d.id !== device.id),
      );
      setForgetting(null);
      say(t("network.forgot", { name: device.name }));
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const address = typed.trim();
    setEmpty(!address);
    if (!address) return toError();
    if (!add.isPending) add.mutate(address);
  };
  const [form, toError] = useErrorFocus(add);
  const error = empty ? t("network.addressEmpty") : fieldError(add.error, "address");
  return (
    <Section id="added-devices" title={t("network.addedTitle")}>
      <p className="text-base text-ink-soft">{t("network.addedLine")}</p>
      {devices.error && <Problem error={devices.error} retry={() => void devices.refetch()} />}
      {devices.data && devices.data.length > 0 && (
        <ul className="flex flex-col divide-y divide-line">
          {devices.data.map((device) => (
            <li key={device.id} className="flex min-h-14 flex-wrap items-center justify-between gap-3 py-2">
              <span className="flex flex-col">
                <span className="text-md text-ink">
                  {device.name}{" "}
                  <Badge>{device.protocol === "airplay" ? t("network.airplay") : t("network.googleCast")}</Badge>
                </span>
                <span className="font-mono text-sm text-muted">{device.address}</span>
              </span>
              <Button
                kind="quiet"
                aria-label={t("network.forgetNamed", { name: device.name })}
                onClick={() => setForgetting(device)}
              >
                {t("network.forget")}
              </Button>
            </li>
          ))}
        </ul>
      )}
      <form ref={form} onSubmit={submit} noValidate data-nav-row="" className="flex flex-wrap items-end gap-3">
        <Field
          label={t("network.address")}
          value={typed}
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="none"
          inputMode="url"
          className="min-w-[14rem] flex-1 [&_input]:font-mono"
          error={error}
          hint={t("network.addressHint")}
          onChange={(event) => setTyped(event.target.value)}
        />
        <Button type="submit" kind="secondary" busy={add.isPending && t("network.checking")}>
          {t("network.add")}
        </Button>
      </form>
      {add.error != null && !error && <Problem error={asError(add.error)} />}
      {forgetting && (
        <AskFirst
          title={t("network.forgetDevice.title", { name: forgetting.name })}
          confirm={t("network.forgetDevice.confirm")}
          busy={forget.isPending && t("network.forgetting")}
          error={forget.error}
          onConfirm={() => forget.mutate(forgetting)}
          onCancel={() => {
            setForgetting(null);
            forget.reset();
          }}
        >
          <p>{t("network.forgetDevice.more")}</p>
        </AskFirst>
      )}
    </Section>
  );
}

function Pairings() {
  const client = useQueryClient();
  const { t } = useTranslation("settings");
  const say = useSay();
  const pairings = useQuery(pairingsQuery);
  const [forgetting, setForgetting] = useState<Pairing | null>(null);
  const forget = useMutation({
    mutationFn: (pairing: Pairing) =>
      call(
        api.DELETE("/api/v1/network/airplay-pairings/{device_id}", {
          params: { path: { device_id: pairing.device_id } },
        }),
      ),
    onSuccess: (_answer, pairing) => {
      client.setQueryData(pairingsQuery.queryKey, (list: Pairing[] | undefined) =>
        list?.filter((p) => p.device_id !== pairing.device_id),
      );
      setForgetting(null);
      say(t("network.forgotPairing", { name: pairing.name }));
    },
  });
  return (
    <Section id="airplay-pairings" title={t("network.pairingsTitle")}>
      <p className="text-base text-ink-soft">{t("network.pairingsLine")}</p>
      {pairings.error && <Problem error={pairings.error} retry={() => void pairings.refetch()} />}
      {pairings.data?.length === 0 && <p className="text-base text-muted">{t("network.noPairings")}</p>}
      {pairings.data && pairings.data.length > 0 && (
        <ul className="flex flex-col divide-y divide-line">
          {pairings.data.map((pairing) => (
            <li key={pairing.device_id} className="flex min-h-14 flex-wrap items-center justify-between gap-3 py-2">
              <span className="flex flex-col">
                <span className="text-md text-ink">{pairing.name}</span>
                <span className="text-sm text-muted">
                  {t("network.paired", {
                    date: date(new Date(pairing.paired), { year: "numeric", month: "numeric", day: "numeric" }),
                  })}
                </span>
              </span>
              <Button
                kind="quiet"
                aria-label={t("network.forgetNamed", { name: pairing.name })}
                onClick={() => setForgetting(pairing)}
              >
                {t("network.forget")}
              </Button>
            </li>
          ))}
        </ul>
      )}
      {forgetting && (
        <AskFirst
          title={t("network.forgetPairing.title", { name: forgetting.name })}
          confirm={t("network.forgetPairing.confirm")}
          busy={forget.isPending && t("network.forgetting")}
          error={forget.error}
          onConfirm={() => forget.mutate(forgetting)}
          onCancel={() => {
            setForgetting(null);
            forget.reset();
          }}
        >
          <p>{t("network.forgetPairing.more")}</p>
        </AskFirst>
      )}
    </Section>
  );
}
