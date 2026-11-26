// Settings → Network, of it what casting needs (specs/casting.md): the
// casting switch, with why devices can't be reached where the server sees
// it; devices added by address, for networks mDNS doesn't cross; and the
// server's AirPlay pairings, each with Forget. Watching away from home,
// addresses and relays come later.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type FormEvent } from "react";
import { api, call } from "../api";
import type { components } from "../schema";
import { Badge, Button, Field, Notice, Problem, Skeleton, Switch } from "../ui";
import { AreaHead, AskFirst, asError, fieldError, LaterNote, Section, useSay } from "./common";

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
  const status = useQuery(networkQuery);
  return (
    <div className="flex flex-col gap-section" aria-busy={status.isPending || undefined}>
      <AreaHead area="network" line="Casting to TVs on your network: Google Cast and AirPlay devices." />
      {status.error && <Problem error={status.error} retry={() => void status.refetch()} />}
      {status.isPending && <Skeleton className="h-48 w-full max-w-[44rem]" />}
      {status.data && (
        <>
          <Casting status={status.data} />
          <AddedDevices />
          <Pairings />
        </>
      )}
      <LaterNote>Watching away from home, the server's addresses and relays come in a later version of Bosh.</LaterNote>
    </div>
  );
}

function Casting({ status }: { status: Status }) {
  const client = useQueryClient();
  const say = useSay();
  const [saved, setSaved] = useState(false);
  const save = useMutation({
    mutationFn: (casting: boolean) => call(api.PATCH("/api/v1/network/settings", { body: { casting } })),
    onMutate: () => setSaved(false),
    onSuccess: (answer) => {
      client.setQueryData(networkQuery.queryKey, answer);
      setSaved(true);
      say(`Casting ${answer.casting ? "on" : "off"}. Saved.`);
    },
  });
  return (
    <Section id="casting" title="Casting" saved={saved && !save.isPending}>
      <Switch
        label="Cast to TVs on this network"
        checked={status.casting}
        hint={
          status.casting
            ? "On: Bosh looks for Google Cast and AirPlay devices when someone opens the cast menu, and plays on them."
            : "Off: Bosh doesn't look for devices on your network, and lists none."
        }
        onChange={(on) => save.mutate(on)}
      />
      {save.error != null && <Problem error={asError(save.error)} />}
      {!status.reachable && (
        <Notice tone="problem" title="Devices can't reach Bosh.">
          Bosh listens only on this computer, behind a reverse proxy, so a TV can't fetch what it plays. Start it listening on
          the network (--listen 0.0.0.0:2674, or your port) to cast.
        </Notice>
      )}
      {status.docker_bridge && (
        <Notice tone="trouble" title="Bosh runs in Docker without the host's network.">
          Looking for devices doesn't reach past Docker's own network, and a TV can't fetch what it plays from Bosh's
          address there. Run the container with the host's network (network_mode: host) to cast.
        </Notice>
      )}
      <p className="text-sm text-muted">
        For now, the profiles of the owner's account cast. Accounts marked as your household's will, once Bosh can mark them.
      </p>
    </Section>
  );
}

function AddedDevices() {
  const client = useQueryClient();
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
      say(`Added ${device.name}.`);
    },
  });
  const forget = useMutation({
    mutationFn: (device: Added) => call(api.DELETE("/api/v1/network/devices/{id}", { params: { path: { id: device.id } } })),
    onSuccess: (_answer, device) => {
      client.setQueryData(devicesQuery.queryKey, (list: Added[] | undefined) => list?.filter((d) => d.id !== device.id));
      setForgetting(null);
      say(`Forgot ${device.name}.`);
    },
  });
  const submit = (event: FormEvent) => {
    event.preventDefault();
    const address = typed.trim();
    setEmpty(!address);
    if (address && !add.isPending) add.mutate(address);
  };
  const error = empty ? "Enter the device's IP address." : fieldError(add.error, "address");
  return (
    <Section id="added-devices" title="Devices added by address">
      <p className="text-base text-ink-soft">
        For TVs on a network Bosh's search doesn't reach (another VLAN, say). Bosh checks the device
        answers as a Google Cast or AirPlay one before keeping it.
      </p>
      {devices.error && <Problem error={devices.error} retry={() => void devices.refetch()} />}
      {devices.data && devices.data.length > 0 && (
        <ul className="flex flex-col divide-y divide-line">
          {devices.data.map((device) => (
            <li key={device.id} className="flex min-h-14 flex-wrap items-center justify-between gap-3 py-2">
              <span className="flex flex-col">
                <span className="text-md text-ink">
                  {device.name} <Badge>{device.protocol === "airplay" ? "AirPlay" : "Google Cast"}</Badge>
                </span>
                <span className="font-mono text-sm text-muted">{device.address}</span>
              </span>
              <Button kind="quiet" aria-label={`Forget ${device.name}`} onClick={() => setForgetting(device)}>
                Forget
              </Button>
            </li>
          ))}
        </ul>
      )}
      <form onSubmit={submit} noValidate className="flex flex-wrap items-end gap-3">
        <Field
          label="IP address"
          value={typed}
          autoComplete="off"
          spellCheck={false}
          autoCapitalize="none"
          inputMode="url"
          className="min-w-[14rem] flex-1 [&_input]:font-mono"
          error={error}
          hint="With a port, or without: Google Cast's 8009, then AirPlay's 7000, are tried."
          onChange={(event) => setTyped(event.target.value)}
        />
        <Button type="submit" kind="secondary" busy={add.isPending && "Checking the device…"}>
          Add
        </Button>
      </form>
      {add.error != null && !error && <Problem error={asError(add.error)} />}
      {forgetting && (
        <AskFirst
          title={`Forget ${forgetting.name}?`}
          confirm="Forget the device"
          busy={forget.isPending && "Forgetting…"}
          error={forget.error}
          onConfirm={() => forget.mutate(forgetting)}
          onCancel={() => {
            setForgetting(null);
            forget.reset();
          }}
        >
          <p>It's no longer listed unless Bosh's search finds it. You can add it again.</p>
        </AskFirst>
      )}
    </Section>
  );
}

function Pairings() {
  const client = useQueryClient();
  const say = useSay();
  const pairings = useQuery(pairingsQuery);
  const [forgetting, setForgetting] = useState<Pairing | null>(null);
  const forget = useMutation({
    mutationFn: (pairing: Pairing) =>
      call(api.DELETE("/api/v1/network/airplay-pairings/{device_id}", { params: { path: { device_id: pairing.device_id } } })),
    onSuccess: (_answer, pairing) => {
      client.setQueryData(pairingsQuery.queryKey, (list: Pairing[] | undefined) =>
        list?.filter((p) => p.device_id !== pairing.device_id),
      );
      setForgetting(null);
      say(`Forgot the pairing with ${pairing.name}.`);
    },
  });
  return (
    <Section id="airplay-pairings" title="AirPlay pairings">
      <p className="text-base text-ink-soft">
        Apple TVs Bosh paired with, by the PIN each showed. A pairing is Bosh's, for everyone who casts, and its keys never
        leave the server.
      </p>
      {pairings.error && <Problem error={pairings.error} retry={() => void pairings.refetch()} />}
      {pairings.data?.length === 0 && <p className="text-base text-muted">None yet: casting to a device that asks for a PIN pairs with it.</p>}
      {pairings.data && pairings.data.length > 0 && (
        <ul className="flex flex-col divide-y divide-line">
          {pairings.data.map((pairing) => (
            <li key={pairing.device_id} className="flex min-h-14 flex-wrap items-center justify-between gap-3 py-2">
              <span className="flex flex-col">
                <span className="text-md text-ink">{pairing.name}</span>
                <span className="text-sm text-muted">Paired {new Date(pairing.paired).toLocaleDateString()}</span>
              </span>
              <Button kind="quiet" aria-label={`Forget ${pairing.name}`} onClick={() => setForgetting(pairing)}>
                Forget
              </Button>
            </li>
          ))}
        </ul>
      )}
      {forgetting && (
        <AskFirst
          title={`Forget the pairing with ${forgetting.name}?`}
          confirm="Forget the pairing"
          busy={forget.isPending && "Forgetting…"}
          error={forget.error}
          onConfirm={() => forget.mutate(forgetting)}
          onCancel={() => {
            setForgetting(null);
            forget.reset();
          }}
        >
          <p>The next cast to it asks for a new PIN, unless it's open to everyone on your network.</p>
        </AskFirst>
      )}
    </Section>
  );
}
