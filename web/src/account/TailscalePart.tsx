// Account → Sign-in's Tailscale (specs/accounts.md#tailscale; mockups/web/sign-on.js,
// accountSections): the Tailscale user linked to the account, and unlinking
// it; or linking this device's user, from a browser straight on the
// server's tailnet; or where to open Bosh to link one. Linking and
// unlinking ask for the password first, as any change to signing in does.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useId, useState, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import { asError, Section } from "../settings/common";
import { tailscaleDeviceQuery } from "../signin/tailscale";
import { AskFirst, Badge, Button, Notice, Problem } from "../ui";

/** The account's ways in: its password, and its links. */
export const ownSignInQuery = {
  queryKey: ["account", "sign-in"],
  queryFn: () => call(api.GET("/api/v1/account/sign-in")),
};

const mono = <span className="font-mono [overflow-wrap:anywhere]" />;

export function TailscalePart() {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const own = useQuery(ownSignInQuery);
  const device = useQuery(tailscaleDeviceQuery);
  const [asking, setAsking] = useState<"link" | "unlink" | null>(null);
  const [out, setOut] = useState(false);
  const outHint = useId();
  const [done, setDone] = useState<string | null>(null);
  const link = own.data?.links.find((l) => l.kind === "tailscale");
  const afresh = () => {
    void client.invalidateQueries({ queryKey: ownSignInQuery.queryKey });
    void client.invalidateQueries({ queryKey: tailscaleDeviceQuery.queryKey });
  };
  const linking = useMutation({
    mutationFn: () => call(api.POST("/api/v1/account/sign-in/tailscale")),
    onMutate: () => setDone(null),
    onSuccess: () => {
      setAsking(null);
      setDone(t("tailscale.linked"));
      afresh();
    },
  });
  const unlinking = useMutation({
    mutationFn: (provider: string) =>
      call(
        api.DELETE("/api/v1/account/sign-in/links/{provider}", {
          params: { path: { provider }, query: { sign_out: out } },
        }),
      ),
    onMutate: () => setDone(null),
    onSuccess: (answer) => {
      setAsking(null);
      setDone(answer.signed_out > 0 ? t("tailscale.unlinkedOut") : t("tailscale.unlinked"));
      afresh();
    },
  });
  const here = device.data;
  // Off, and nothing linked: nothing to show.
  if (!link && !here) return null;
  const login = here?.login;
  let body: ReactNode;
  if (link) {
    body = (
      <>
        <p className="text-base text-ink-soft">
          <Trans t={t} i18nKey="tailscale.linkedTo" values={{ login: link.name }} components={{ mono }} />
        </p>
        <div>
          <Button
            kind="secondary"
            onClick={() => {
              setOut(false);
              unlinking.reset();
              setAsking("unlink");
            }}
          >
            {t("tailscale.unlink")}
          </Button>
        </div>
      </>
    );
  } else if (here?.state === "unlinked" && login) {
    body = (
      <>
        <p className="text-base text-ink-soft">
          <Trans t={t} i18nKey="tailscale.thisDevice" values={{ login }} components={{ mono }} />
        </p>
        <div className="flex flex-col items-start gap-1.5">
          <Button
            kind="secondary"
            icon="link"
            onClick={() => {
              linking.reset();
              setAsking("link");
            }}
          >
            {t("tailscale.link", { login })}
          </Button>
          <p className="text-sm text-muted">{t("tailscale.linkHint")}</p>
        </div>
      </>
    );
  } else if (here?.state === "linked" && login) {
    body = (
      <p className="text-base text-ink-soft">
        <Trans t={t} i18nKey="tailscale.linkedElsewhere" values={{ login }} components={{ mono }} />
      </p>
    );
  } else if (here?.state === "tagged" || here?.state === "shared_in" || here?.state === "routes") {
    body = <p className="text-base text-ink-soft">{t(`tailscale.device.${here.state}`)}</p>;
  } else {
    body = (
      <p className="text-base text-ink-soft">
        {here?.address ? (
          <Trans t={t} i18nKey="tailscale.openAt" values={{ address: here.address }} components={{ mono }} />
        ) : (
          t("tailscale.openOnTailnet")
        )}
      </p>
    );
  }
  return (
    <Section
      id="sign-in-tailscale"
      title={t("tailscale.title")}
      badge={link ? <Badge tone="ok">{t("tailscale.linkedBadge")}</Badge> : undefined}
    >
      {body}
      <div role="status" className="empty:absolute">
        {done && <Notice tone="good" live={false} title={done} />}
      </div>
      {asking === "link" && login && (
        <AskFirst
          title={t("tailscale.linkTitle", { login })}
          confirm={t("tailscale.linkConfirm")}
          kind="primary"
          busy={linking.isPending && t("tailscale.linking")}
          error={linking.error}
          onConfirm={() => linking.mutate()}
          onCancel={() => setAsking(null)}
        >
          <p>{t("tailscale.linkBody", { login })}</p>
        </AskFirst>
      )}
      {asking === "unlink" && link && (
        <AskFirst
          title={t("tailscale.unlinkTitle")}
          confirm={t("tailscale.unlinkConfirm")}
          kind="primary"
          busy={unlinking.isPending && t("tailscale.unlinking")}
          error={unlinking.error}
          onConfirm={() => unlinking.mutate(link.provider)}
          onCancel={() => setAsking(null)}
        >
          <p>{t("tailscale.unlinkBody")}</p>
          {link.sessions > 0 && (
            <label className="mt-4 flex cursor-pointer items-start gap-3 rounded-md bg-sunken px-4 py-3.5">
              <input
                type="checkbox"
                checked={out}
                onChange={(event) => setOut(event.target.checked)}
                aria-describedby={outHint}
                className="mt-0.5 size-5 shrink-0 accent-primary"
              />
              <span className="flex flex-col gap-0.5">
                <strong className="font-medium">{t("tailscale.signOutToo", { count: link.sessions })}</strong>
                <small id={outHint} className="text-sm leading-snug text-ink-soft">
                  {t("tailscale.thisOneStays")}
                </small>
              </span>
            </label>
          )}
        </AskFirst>
      )}
      {own.error && !own.data && <Problem error={asError(own.error)} retry={() => void own.refetch()} />}
    </Section>
  );
}
