import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Notice } from "../ui";
import { useFollowed } from "./followed";
import { connectionsPolledQuery, connectionsQuery } from "./tasks";

/** A failed lookup can change server health even when no connection was saved. */
export function DnsNotice() {
  const { t } = useTranslation("shell");
  const connections = useQuery(connectionsQuery);
  // Goes on from the page's own answer, so opening it asks once.
  useQuery({
    ...connectionsPolledQuery,
    enabled: connections.data !== undefined,
    initialData: () => connections.data,
    initialDataUpdatedAt: connections.dataUpdatedAt,
    staleTime: connectionsPolledQuery.refetchInterval,
  });
  useFollowed(connectionsQuery, connectionsPolledQuery);
  if (!connections.data?.dns_down) return null;
  return (
    <Notice tone="problem" className="mb-4" title={t("dns.title")}>
      {t("dns.line")}
    </Notice>
  );
}
