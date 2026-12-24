import { useMutation, useQueryClient } from "@tanstack/react-query";
import { useState } from "react";
import { Link } from "react-router";
import { useTranslation } from "react-i18next";
import { api, call } from "./api";
import { destinations } from "./notices";
import type { components } from "./schema";
import { AskFirst, Button, Dialog, DialogCancel, DialogFoot, DialogSave, Field } from "./ui";

export type Service = components["schemas"]["ServiceView"];
export function Destination({ view, shared = false }: { view: Service; shared?: boolean }) {
  const { t } = useTranslation("common");
  const client = useQueryClient();
  const { service, revision, paused, connected, origin, address } = view;
  const [dialog, setDialog] = useState<"edit" | "remove" | null>(null);
  const edit = dialog === "edit";
  const [destination, setDestination] = useState("");
  const [token, setToken] = useState("");
  const email = service === "email";
  const ntfy = service === "ntfy";
  const name = t(`notify.${service}`, { defaultValue: service });
  function close() {
    setDialog(null);
    setDestination("");
    setToken("");
  }
  const send = useMutation({
    mutationFn: (action: string) => {
      const body = { action, service, revision, target: edit ? { destination, token: token || null } : null };
      return shared
        ? call(api.POST("/api/v1/server/notifications", { body }))
        : call(api.POST("/api/v1/notifications/destinations", { body }));
    },
    onSuccess: async (_, action) => {
      if (action !== "test") close();
      await client.invalidateQueries({ queryKey: shared ? ["notification-services"] : destinations.queryKey });
    },
  });
  // The status line is there before it says anything, so screen readers hear it.
  const result = (
    <>
      {send.error && (
        <p role="alert" className="text-danger">
          {send.error.message}
        </p>
      )}
      <p role="status" className="empty:sr-only">
        {send.isSuccess && send.variables === "test" && t("notify.sent")}
      </p>
    </>
  );
  return (
    <div className="flex flex-col gap-2 border-t border-line pt-4">
      <p className="font-semibold">{shared ? t("notify.shared") : name}</p>
      {email ? (
        <>
          <p className="break-all">{address || t("notify.verify")}</p>
          <Link to="/account/email">{t("notify.manage")}</Link>
        </>
      ) : (
        connected && (
          <p className="text-ink-soft">
            {paused ? t("notify.paused") : view.failed ? t("notify.failed") : t("notify.saved")}
          </p>
        )
      )}
      <div className="flex flex-wrap gap-2">
        {!paused && connected && (
          <Button kind="secondary" disabled={send.isPending} onClick={() => send.mutate("test")}>
            {t("notify.test")}
          </Button>
        )}
        {!email && !paused && (
          <Button
            kind="secondary"
            onClick={() => {
              send.reset();
              setDialog("edit");
            }}
          >
            {connected ? t("notify.replace") : t("notify.setup", { name })}
          </Button>
        )}
        {!email && connected && (
          <Button
            kind="quiet-danger"
            onClick={() => {
              send.reset();
              setDialog("remove");
            }}
          >
            {t("notify.disconnect")}
          </Button>
        )}
      </div>
      {!dialog && result}
      {edit && (
        <Dialog
          open
          title={t("notify.setup", { name })}
          onClose={() => {
            close();
            send.reset();
          }}
          editor={{ saving: send.isPending }}
          description={ntfy ? t("notify.readers", { origin }) : t("notify.channel")}
        >
          <form
            className="flex flex-col gap-4"
            onSubmit={(e) => {
              e.preventDefault();
              send.mutate("save");
            }}
          >
            <Field label={ntfy ? t("notify.topic") : t("notify.hook")}>
              {(control) => (
                <input
                  {...control}
                  type="password"
                  autoComplete="new-password"
                  required
                  maxLength={ntfy ? 64 : 2048}
                  value={destination}
                  onChange={(e) => {
                    setDestination(e.target.value);
                    send.reset();
                  }}
                />
              )}
            </Field>
            {ntfy && (
              <Field label={t("notify.token")}>
                {(control) => (
                  <input
                    {...control}
                    type="password"
                    autoComplete="new-password"
                    value={token}
                    onChange={(e) => {
                      setToken(e.target.value);
                      send.reset();
                    }}
                  />
                )}
              </Field>
            )}
            {result}
            <DialogFoot sticky>
              <DialogCancel>{t("notify.cancel")}</DialogCancel>
              <DialogSave kind="secondary" ready={!!destination && !send.isPending}>
                {shared ? t("notify.testSave") : t("notify.save")}
              </DialogSave>
              {!shared && (
                <Button kind="secondary" disabled={!destination || send.isPending} onClick={() => send.mutate("test")}>
                  {t("notify.test")}
                </Button>
              )}
            </DialogFoot>
          </form>
        </Dialog>
      )}
      {dialog === "remove" && (
        <AskFirst
          title={t("notify.remove", { name })}
          confirm={t("notify.disconnect")}
          onCancel={close}
          onConfirm={() => send.mutate("remove")}
          busy={send.isPending && t("notify.removing")}
          error={send.error}
        >
          {t("notify.forget")}
        </AskFirst>
      )}
    </div>
  );
}
