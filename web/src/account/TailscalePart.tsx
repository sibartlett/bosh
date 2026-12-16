// Account → Sign-in's Tailscale (specs/accounts.md#tailscale; mockups/web/sign-on.js,
// accountSections): the Tailscale user linked to the account, and unlinking
// it; or linking this device's user, from a browser straight on the
// server's tailnet; or where to open Bosh to link one. Linking and
// unlinking ask for the password first, as any change to signing in does.
import { useMutation, useQuery, useQueryClient } from "@tanstack/react-query";
import { useState, type ReactNode } from "react";
import { Trans, useTranslation } from "react-i18next";
import { api, call } from "../api";
import { asError, Section } from "../settings/common";
import { tailscaleDeviceQuery } from "../signin/tailscale";
import { AskFirst, Badge, Button, mono, Notice, Problem } from "../ui";
import { ownSignInQuery } from "./data";
import { UnlinkAsk } from "./parts";

export function TailscalePart() {
  const { t } = useTranslation("account");
  const client = useQueryClient();
  const own = useQuery(ownSignInQuery);
  const device = useQuery(tailscaleDeviceQuery);
  const [asking, setAsking] = useState<"link" | "unlink" | null>(null);
  const [done, setDone] = useState<string | null>(null);
  const link = own.data?.links.find((l) => l.kind === "tailscale");
  const answered = (said: string) => {
    setAsking(null);
    setDone(said);
    void client.invalidateQueries({ queryKey: ownSignInQuery.queryKey });
    void client.invalidateQueries({ queryKey: tailscaleDeviceQuery.queryKey });
  };
  const linking = useMutation({
    mutationFn: () => call(api.POST("/api/v1/account/sign-in/tailscale")),
    onMutate: () => setDone(null),
    onSuccess: () => answered(t("tailscale.linked")),
  });
  const unlinking = useMutation({
    mutationFn: ({ provider, signOut }: { provider: string; signOut: boolean }) =>
      call(
        api.DELETE("/api/v1/account/sign-in/links/{provider}", {
          params: { path: { provider }, query: { sign_out: signOut } },
        }),
      ),
    onMutate: () => setDone(null),
    onSuccess: (answer) => answered(answer.signed_out > 0 ? t("tailscale.unlinkedOut") : t("tailscale.unlinked")),
  });
  const ask = (what: "link" | "unlink") => {
    linking.reset();
    unlinking.reset();
    setAsking(what);
  };
  const here = device.data;
  // Off, and nothing linked: nothing to show.
  if (!link && !here) return null;
  const login = here?.login;
  const line = (children: ReactNode) => <p className="text-base text-ink-soft">{children}</p>;
  let body: ReactNode;
  if (link) {
    body = (
      <>
        {line(<Trans t={t} i18nKey="tailscale.linkedTo" values={{ login: link.name }} components={{ mono }} />)}
        <div>
          <Button kind="secondary" onClick={() => ask("unlink")}>
            {t("tailscale.unlink")}
          </Button>
        </div>
      </>
    );
  } else if (here?.state === "unlinked" && login) {
    body = (
      <>
        {line(<Trans t={t} i18nKey="tailscale.thisDevice" values={{ login }} components={{ mono }} />)}
        <div className="flex flex-col items-start gap-1.5">
          <Button kind="secondary" icon="link" onClick={() => ask("link")}>
            {t("tailscale.link", { login })}
          </Button>
          <p className="text-sm text-muted">{t("tailscale.linkHint")}</p>
        </div>
      </>
    );
  } else if (here?.state === "linked" && login) {
    body = line(<Trans t={t} i18nKey="tailscale.linkedElsewhere" values={{ login }} components={{ mono }} />);
  } else if (here?.state === "tagged" || here?.state === "shared_in" || here?.state === "routes") {
    body = line(t(`tailscale.device.${here.state}`));
  } else {
    body = line(
      here?.address ? (
        <Trans t={t} i18nKey="tailscale.openAt" values={{ address: here.address }} components={{ mono }} />
      ) : (
        t("tailscale.openOnTailnet")
      ),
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
        <UnlinkAsk
          title={t("tailscale.unlinkTitle")}
          confirm={t("tailscale.unlinkConfirm")}
          busy={unlinking.isPending && t("tailscale.unlinking")}
          error={unlinking.error}
          sessions={link.sessions}
          signOut={{ label: t("tailscale.signOutToo", { count: link.sessions }), hint: t("tailscale.thisOneStays") }}
          onConfirm={(signOut) => unlinking.mutate({ provider: link.provider, signOut })}
          onCancel={() => setAsking(null)}
        >
          <p>{t("tailscale.unlinkBody")}</p>
        </UnlinkAsk>
      )}
      {own.error && !own.data && <Problem error={asError(own.error)} retry={() => void own.refetch()} />}
    </Section>
  );
}
