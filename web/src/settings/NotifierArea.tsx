import { type QueryClient, useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type Dispatch, type SetStateAction } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams, useLocation } from "react-router";
import { api, call } from "../api";
import { inTurn } from "../askedAs";
import { Destination, type Service } from "../Destination";
import { destinations } from "../notices";
import { AskFirst, Button, Field, Problem, buttonClass } from "../ui";
import { AreaHead, Section, useArrived } from "./common";
import { connectionsQuery } from "./tmdb";

export const policies = {
  queryKey: ["notification-services"],
  queryFn: () => call(api.GET("/api/v1/server/notifications")),
};

const hub = "/settings/notifications";
export function AddServices({ existing = [] }: { existing?: string[] }) {
  const { t } = useTranslation("settings");
  const { pathname } = useLocation();
  return (
    <div className="flex flex-wrap gap-3">
      {["ntfy", "discord"]
        .filter((id) => !existing.includes(id))
        .map((id) => (
          <Link key={id} className={buttonClass("secondary")} state={{ back: pathname }} to={hub + "/new/" + id}>
            {t(`notifiers.add.${id}`, { defaultValue: id })}
          </Link>
        ))}
    </div>
  );
}

type SetTyped = Dispatch<SetStateAction<string | undefined>>;

/**
 * Who may use a service. Adding it, or saving ntfy's address, says the address
 * too, and what the service was as that was asked for; else both stay as saved.
 */
type Change = {
  service: string;
  audience: string;
  address?: { origin: string; revision?: string | null; confirm: boolean };
};

/** The services as last read, or read now where one has been changed since. */
const policiesNow = async (client: QueryClient) => {
  const known = client.getQueryState<Awaited<ReturnType<typeof policies.queryFn>>>(policies.queryKey);
  return known?.data && !known.isInvalidated ? known.data : policies.queryFn();
};

/**
 * Saves who may use a service, and ntfy's address, one change after another;
 * `saved` is called as it's answered.
 */
function useSavePolicy(setTyped: SetTyped, saved?: () => void) {
  const client = useQueryClient();
  return useMutation({
    scope: { id: "notification-services" },
    mutationFn: ({ service, audience, address }: Change) =>
      inTurn([
        // The save before gave it another revision: read again if it hasn't been.
        async () =>
          address ?? {
            ...(await policiesNow(client)).find((v) => v.service === service),
            confirm: false,
          },
        ({ origin, revision, confirm }) =>
          call(
            api.PUT("/api/v1/server/notifications", {
              body: { service, audience, revision, confirm, origin: service === "ntfy" ? origin : null },
            }),
          ),
      ]),
    // Refused as someone else changed it, it's sent again about what it is now.
    onError: () => void client.invalidateQueries({ queryKey: policies.queryKey }),
    onSuccess: async (_, change) => {
      saved?.();
      await Promise.all(
        [policies.queryKey, connectionsQuery.queryKey, destinations.queryKey].map((queryKey) =>
          client.invalidateQueries({ queryKey }),
        ),
      );
      // Until the saved address is read back, the one typed stays rather than the old one returning.
      if (client.getQueryState(policies.queryKey)?.status === "success")
        setTyped((now) => (now === change.address?.origin ? undefined : now));
    },
  });
}

export function NotifierArea() {
  const { t } = useTranslation("settings");
  const query = useQuery(policies);
  const { service } = useParams();
  const { state, hash } = useLocation();
  // Opened at one service, who may use it has focus.
  useArrived(!!query.data?.some((v) => hash === "#" + v.service), () =>
    document.getElementById(hash.slice(1))?.closest("section")?.querySelector("select")?.focus(),
  );
  const existing = query.data?.filter((v) => v.configured).map((v) => v.service) ?? [];
  const back = state?.back === hub ? hub : "/settings/connections";
  // An address still being typed: above the form, which starts over once a service added is listed.
  const [typed, setTyped] = useState<string>();
  // The page's, not the form's, which goes once the service added is listed, before the page has gone on.
  const add = useSavePolicy(setTyped);
  return (
    <div className="flex max-w-[44rem] flex-col gap-section">
      <AreaHead
        area="notifications"
        back={
          service
            ? { to: back, label: t(back === hub ? "areas.notifications.name" : "areas.connections.name") }
            : undefined
        }
      />
      {query.error && <Problem error={query.error} retry={() => void query.refetch()} />}
      {query.data
        ?.filter((v) => (service ? v.service === service : v.configured || v.service === "email"))
        .map((v) => (
          <Policy key={v.service} view={v} back={back} typed={typed} setTyped={setTyped} />
        ))}
      {service && !existing.includes(service) && ["ntfy", "discord"].includes(service) && query.data && (
        <Policy
          key={service}
          back={back}
          typed={typed}
          setTyped={setTyped}
          add={add}
          view={{ service, connected: false, configured: false, paused: true, failed: false, audience: "off" }}
        />
      )}
      {!service && <AddServices existing={existing} />}
    </div>
  );
}
function Policy(props: {
  view: Service;
  back: string;
  typed?: string;
  setTyped: SetTyped;
  /** Saves one being added. */
  add?: ReturnType<typeof useSavePolicy>;
}) {
  const { view, back, typed, setTyped } = props;
  const { service, configured, revision } = view;
  const { t } = useTranslation("settings");
  const navigate = useNavigate();
  // Who may use the one being added.
  const [chosen, setChosen] = useState(view.audience ?? "off");
  const origin = typed ?? view.origin ?? "";
  // The question before a new address, about the service as it was then: it goes if that's changed since.
  const [asking, setAsking] = useState<{ revision: Service["revision"] } | null>(null);
  const confirm = asking !== null && asking.revision === revision;
  const email = service === "email";
  const adding = !configured && !email;
  const own = useSavePolicy(setTyped, () => setAsking(null));
  const save = props.add ?? own;
  // Shown as chosen at once.
  const audience = adding ? chosen : save.isPending ? save.variables.audience : (view.audience ?? "off");
  // Changing who may use it leaves an address still being typed unsaved.
  const change = (to: Omit<Change, "service">) =>
    save.mutate(
      { service, ...to },
      // Not once the page has been left.
      { onSuccess: () => adding && navigate(hub + "#" + service, { replace: true }) },
    );
  return (
    <Section
      id={service}
      title={
        adding
          ? t(`notifiers.add.${service}`, { defaultValue: service })
          : t(`notifiers.name.${service}`, { defaultValue: service })
      }
    >
      <Field label={t("notifiers.audience")}>
        {(control) => (
          <select
            {...control}
            disabled={adding && save.isPending}
            value={audience}
            onChange={(e) => (adding ? setChosen(e.target.value) : change({ audience: e.target.value }))}
          >
            {["off", "admins", "everyone"].map((v) => (
              <option key={v} value={v}>
                {t(`notifiers.${v}`, { defaultValue: v })}
              </option>
            ))}
          </select>
        )}
      </Field>
      {service === "ntfy" && (
        <Field label={t("notifiers.origin")}>
          {(control) => (
            <input {...control} type="url" required value={origin} onChange={(e) => setTyped(e.target.value)} />
          )}
        </Field>
      )}
      {email ? (
        <Link to="/settings/connections/smtp" state={{ notifications: true }}>
          {t(configured ? "mail.manage" : "mail.setup")}
        </Link>
      ) : (
        <>
          {(adding || (origin !== view.origin && service === "ntfy")) && (
            <div className="flex flex-wrap gap-3">
              <Button
                disabled={save.isPending || (service === "ntfy" && !origin)}
                onClick={() => (adding ? change({ audience, address: { origin, confirm } }) : setAsking({ revision }))}
              >
                {t(adding ? "notifiers.create" : "notifiers.save")}
              </Button>
              {adding && (
                <Link className={buttonClass("quiet")} to={back}>
                  {t("notifiers.cancel")}
                </Link>
              )}
            </div>
          )}
          {!adding && (!view.paused || view.connected) && <Destination key={revision} view={view} shared />}
        </>
      )}
      {save.error && !confirm && (
        <p role="alert" className="text-danger">
          {save.error.message}
        </p>
      )}
      {confirm && (
        <AskFirst
          title={t("notifiers.change")}
          confirm={t("notifiers.save")}
          busy={save.isPending && t("notifiers.saving")}
          error={save.error}
          onConfirm={() => change({ audience, address: { origin, revision, confirm } })}
          onCancel={() => setAsking(null)}
        >
          {t("notifiers.reset")}
        </AskFirst>
      )}
    </Section>
  );
}
