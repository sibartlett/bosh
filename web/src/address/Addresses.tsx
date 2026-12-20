// Both addresses, wherever Bosh hands its address out (DESIGN.md#boshs-address):
// Bosh's address first and larger, then the address on this network,
// smaller, for a TV or app at home. Before Bosh's address is set, only the
// latter. And, where something needs Bosh's address at a plain `http://`
// one (the Download menu, Downloads, passkeys), the link that opens the
// same page there: no banner, no redirect.
import { useState } from "react";
import { Trans, useTranslation } from "react-i18next";
import { Button, cx, Icon, mono } from "../ui";
import { bare, sameAt, useAddresses } from "./data";

/**
 * Bosh's address and the address on this network, each with Copy. `path`
 * follows each (an invitation's); `page` leaves Bosh's address out, where
 * the page already shows it on a line of its own; `label` names Bosh's
 * address for what it's for ("The invitation").
 */
export function Addresses(props: {
  path?: string;
  page?: boolean;
  label?: string;
  purpose?: string;
  /** The addresses as a page that asked the server has them, in place of who's signed in's. */
  given?: { main: string | null; local: string | null };
}) {
  const { t } = useTranslation("common");
  const signedIn = useAddresses();
  const { main, local } = props.given ?? signedIn;
  const admin = signedIn.admin;
  const [said, setSaid] = useState("");
  const path = props.path ?? "";
  const copy = async (url: string, which: "main" | "local") => {
    setSaid("");
    try {
      await navigator.clipboard.writeText(url);
      // For an administrator, the local one says what it lacks, once Bosh's address is there to point to.
      const words =
        which === "main"
          ? t("address.copiedMain")
          : main && admin
            ? t("address.copiedLocalMore")
            : t("address.copiedLocal");
      requestAnimationFrame(() => setSaid(words));
    } catch {
      requestAnimationFrame(() => setSaid(t("address.copyFailed")));
    }
  };
  const rows: { kind: "main" | "local"; name: string; url: string; line?: string }[] = [];
  if (main && !props.page) rows.push({ kind: "main", name: props.label ?? t("address.main"), url: `${main}${path}` });
  if (local)
    rows.push({
      kind: "local",
      name: t("address.local"),
      url: `${local}${path}`,
      line: props.purpose ?? t("address.forTv"),
    });
  if (!rows.length) return null;
  return (
    <div className="flex flex-col gap-2">
      <ul className="flex flex-col divide-y divide-line">
        {rows.map((row) => (
          <li key={row.kind} className="flex flex-wrap items-center justify-between gap-x-4 gap-y-2 py-2.5">
            <span className="flex min-w-0 flex-1 flex-col gap-0.5">
              <span className={cx("font-semibold", row.kind === "main" ? "text-md text-ink" : "text-sm text-ink-soft")}>
                {row.name}
              </span>
              <span
                className={cx(
                  "font-mono [overflow-wrap:anywhere]",
                  row.kind === "main" ? "text-base text-ink" : "text-sm text-ink-soft",
                )}
              >
                {row.url}
              </span>
              {row.line && <small className="text-sm text-muted">{row.line}</small>}
            </span>
            <Button
              kind={row.kind === "main" ? "secondary" : "quiet"}
              aria-label={row.kind === "main" ? t("address.copyMain") : t("address.copyLocal")}
              onClick={() => void copy(row.url, row.kind)}
            >
              <Icon name="copy" className="size-4" />
              {t("address.copy")}
            </Button>
          </li>
        ))}
      </ul>
      <p className="text-sm text-ink-soft empty:hidden" role="status">
        {said}
      </p>
    </div>
  );
}

/**
 * Where this needs Bosh's address: a link that opens this page there, or,
 * before it's set, who sets it up. `name` and `url` stand in for Bosh's
 * address where something else belongs elsewhere (passkeys' own address).
 */
export function OpenAt(props: { url?: string | null; className?: string }) {
  const { t } = useTranslation("common");
  const { main } = useAddresses();
  const url = props.url ?? main;
  if (!url) return <span className={props.className}>{t("address.adminSets")}</span>;
  return (
    <a href={sameAt(url)} className={cx("font-semibold", props.className)}>
      <Trans t={t} i18nKey="address.openAt" values={{ name: bare(url) }} components={{ mono }} />
    </a>
  );
}
