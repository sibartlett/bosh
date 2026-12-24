import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type Dispatch, type SetStateAction } from "react";
import { useTranslation } from "react-i18next";
import { Link, useNavigate, useParams, useLocation } from "react-router";
import { api, call } from "../api";
import { Destination, type Service } from "../Destination";
import { destinations } from "../notices";
import type { components } from "../schema";
import { AskFirst, Button, Field, Problem, buttonClass } from "../ui";
import { AreaHead, Section } from "./common";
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

/** Saves who may use a service, and ntfy's address; `saved` is called as it's answered. */
function useSavePolicy(setTyped: SetTyped, saved?: () => void) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: ({ origin, ...change }: components["schemas"]["NotificationPolicy"]) =>
      call(
        api.PUT("/api/v1/server/notifications", {
          body: { ...change, origin: change.service === "ntfy" ? origin : null },
        }),
      ),
    onSuccess: async (_, change) => {
      saved?.();
      await Promise.all(
        [policies.queryKey, connectionsQuery.queryKey, destinations.queryKey].map((queryKey) =>
          client.invalidateQueries({ queryKey }),
        ),
      );
      // Until the saved address is read back, the one typed stays rather than the old one returning.
      if (client.getQueryState(policies.queryKey)?.status === "success")
        setTyped((now) => (now === change.origin ? undefined : now));
    },
  });
}

export function NotifierArea() {
  const { t } = useTranslation("settings");
  const query = useQuery(policies);
  const { service } = useParams();
  const { state } = useLocation();
  const existing = query.data?.filter((v) => v.configured).map((v) => v.service) ?? [];
  const back = state?.back === hub ? hub : "/settings/connections";
  // An address still being typed: above the form, which starts over as what's saved changes.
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
          <Policy key={v.service + v.revision + v.audience} view={v} back={back} typed={typed} setTyped={setTyped} />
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
  const { hash } = useLocation();
  const [audience, setAudience] = useState(view.audience ?? "off");
  const origin = typed ?? view.origin ?? "";
  const [confirm, setConfirm] = useState(false);
  const email = service === "email";
  const adding = !configured && !email;
  const own = useSavePolicy(setTyped, () => setConfirm(false));
  const save = props.add ?? own;
  // Changing who may use it leaves an address still being typed unsaved.
  const change = (to: { audience: string; origin?: string | null }) =>
    save.mutate(
      { service, revision, confirm, ...to },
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
            autoFocus={hash === "#" + service}
            disabled={save.isPending}
            value={adding ? audience : (view.audience ?? "off")}
            onChange={(e) =>
              adding ? setAudience(e.target.value) : change({ audience: e.target.value, origin: view.origin })
            }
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
                onClick={() => (adding ? change({ audience, origin }) : setConfirm(true))}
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
          {!adding && (!view.paused || view.connected) && <Destination view={view} shared />}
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
          onConfirm={() => change({ audience, origin })}
          onCancel={() => setConfirm(false)}
        >
          {t("notifiers.reset")}
        </AskFirst>
      )}
    </Section>
  );
}
