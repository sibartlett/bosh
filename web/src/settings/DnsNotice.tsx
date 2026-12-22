import { useQuery } from "@tanstack/react-query";
import { useTranslation } from "react-i18next";
import { Notice } from "../ui";
import { connectionsQuery } from "./tasks";

/** A failed lookup can change server health even when no connection was saved. */
export function DnsNotice() {
  const { t } = useTranslation("shell");
  const connections = useQuery({ ...connectionsQuery, refetchInterval: 30_000 });
  if (!connections.data?.dns_down) return null;
  return (
    <Notice tone="problem" className="mb-4" title={t("dns.title")}>
      {t("dns.line")}
    </Notice>
  );
}
