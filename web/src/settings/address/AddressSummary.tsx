// Network's own page leads with Bosh's address (DESIGN.md#boshs-address):
// the name, how it's reached, whether its checks passed, and both
// addresses. Each check is passed, failed or pending as its own pill on the
// Address page says: slow passes; the phone at home, or a name leading
// elsewhere, is pending.
import { useQuery, useQueryClient } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Link } from "react-router";
import { Section } from "../common";
import { retryNetwork } from "../ProxiesSection";
import { Badge, Icon, Problem, Skeleton } from "../../ui";
import { Addresses } from "../../address/Addresses";
import { addressQuery, checksStanding } from "./data";

export function AddressSummary() {
  const { t } = useTranslation("settings");
  const client = useQueryClient();
  const address = useQuery(addressQuery);
  const view = address.data;
  const standing = view && view.way !== "home" ? checksStanding(view) : null;
  const badge =
    standing === "failed" ? (
      <Badge tone="bad">{t("address.summary.failed")}</Badge>
    ) : standing === "passed" ? (
      <Badge tone="ok">{t("address.summary.checked")}</Badge>
    ) : standing === "pending" ? (
      <Badge>{t("address.summary.notChecked")}</Badge>
    ) : null;
  return (
    <Section id="address-summary" title={t("address.title")} badge={badge}>
      {address.error && <Problem error={address.error} retry={() => void retryNetwork(client)} />}
      {address.isPending && <Skeleton className="h-16 w-full" />}
      {view && (
        <>
          <Link
            to="/settings/network/address"
            className="flex min-h-14 items-center gap-3 rounded-md text-ink no-underline hover:bg-sunken"
          >
            <Icon name="globe" className="size-6 flex-none text-ink-soft" />
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
              {view.way === "home" ? (
                <>
                  <strong className="font-semibold">{t("address.summary.onlyAtHome")}</strong>
                  <small className="text-sm text-muted">{t("address.summary.setUp")}</small>
                </>
              ) : (
                <>
                  <strong className="font-mono font-semibold [overflow-wrap:anywhere]">{view.name}</strong>
                  <small className="text-sm text-muted">
                    {view.way === "home_https"
                      ? t("address.summary.homeHttps")
                      : t("address.summary.through", { way: t(`address.summary.way.${view.way}`) })}
                    {standing === "failed" && t("address.summary.seeFailed")}
                  </small>
                </>
              )}
            </span>
            <Icon name="right" className="size-5 flex-none text-muted" />
          </Link>
          <Addresses page given={{ main: view.url ?? null, local: view.local ?? null }} />
        </>
      )}
    </Section>
  );
}
