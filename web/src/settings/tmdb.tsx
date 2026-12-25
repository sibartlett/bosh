import { connectionsQuery } from "./tasks";
export { connectionsQuery };
// TMDB's key, as Settings → Connections and setup's "Your server" step
// share it: whether this copy has one built in, the owner's connection,
// saving a key (checked with TMDB before it's kept), why TMDB refused one,
// and the credit its terms ask for.
import { useTranslation } from "react-i18next";
import { useMutation, useQueryClient } from "@tanstack/react-query";
import { api, call } from "../api";
import type { components } from "../schema";
import { i18n, t } from "../i18n";
import { refreshRequests } from "../requests/data";
import { connectionReason } from "./connectionReasons";
import { asError, callWithReason, reasonOf } from "./common";
import tmdbLogo from "./tmdb.svg";

export type Connection = components["schemas"]["ConnectionView"];

/** The secret TMDB's key is kept as. */
export const KEY = "api_key";

/**
 * Why TMDB didn't take a key, or isn't working, from the reason the server
 * gives (`tmdb.key_refused`, `cant_connect`): in words from
 * `settings:tmdb.reasons`, as reasons are codes the client words
 * (specs/integrations.md#health); one with none there, nothing.
 */
export function ownReason(reason: string): string | undefined {
  const key = `settings:tmdb.reasons.${reason}`;
  // Only a reason's own words ("tmdb" alone is the group of TMDB's), in
  // the language shown or the one it falls back to.
  const words = i18n.languages
    .map((language) => i18n.getResource(language, "settings", `tmdb.reasons.${reason}`) as unknown)
    .find(Boolean);
  return typeof words === "string"
    ? t(key as `settings:tmdb.reasons.${"cant_connect" | "tmdb.key_refused" | "tmdb.no_key"}`)
    : undefined;
}

export const integrationsQuery = {
  queryKey: ["settings", "integrations"],
  queryFn: () => call(api.GET("/api/v1/integrations")),
};

/** What the two lists say of TMDB: a key built into this copy, and the owner's connection. */
export function tmdbOf(
  integrations: components["schemas"]["IntegrationList"] | undefined,
  connections: components["schemas"]["ConnectionList"] | undefined,
): { builtIn: boolean; connection: Connection | null } {
  return {
    builtIn: integrations?.items.find((i) => i.id === "tmdb")?.built_in.includes(KEY) ?? false,
    connection: connections?.items.find((c) => c.integration === "tmdb") ?? null,
  };
}

/**
 * Why a key wasn't kept: at its field when it's about the key (TMDB's own
 * reasons, `tmdb.key_refused`), else for the foot of the form, as with
 * TMDB out of reach the key may be fine. In words for a reason known here,
 * else the server's message.
 */
export function notKept(error: unknown): { ofKey?: string; other?: Error } {
  if (error == null) return {};
  const reason = reasonOf(error);
  const words = reason && (ownReason(reason) ?? connectionReason(reason, t("settings:connections.tmdb")));
  if (reason?.startsWith("tmdb.")) return { ofKey: words ?? asError(error).message };
  return { other: words ? new Error(words) : asError(error) };
}

/**
 * Saving a key: on the connection there is, else on a new one. The
 * connection as saved goes into the list at once, so the next save
 * changes it rather than adding another.
 */
export function useSaveTmdbKey(connection: Connection | null, onSaved?: () => void) {
  const client = useQueryClient();
  return useMutation({
    mutationFn: (key: string) =>
      connection
        ? callWithReason(
            api.PATCH("/api/v1/connections/{id}", {
              params: { path: { id: connection.id } },
              body: { settings: { [KEY]: key } },
            }),
          )
        : callWithReason(
            api.POST("/api/v1/connections", { body: { integration: "tmdb", name: "TMDB", settings: { [KEY]: key } } }),
          ),
    onSettled: () => {
      void client.invalidateQueries({ queryKey: connectionsQuery.queryKey });
    },
    onSuccess: (answer) => {
      client.setQueryData(connectionsQuery.queryKey, (list: { items: Connection[] } | undefined) => {
        const others = (list?.items ?? []).filter((c) => c.id !== answer.connection.id);
        return { ...list, items: [...others, answer.connection] };
      });
      // What may be requested, and from where, follows TMDB.
      refreshRequests(client);
      onSaved?.();
    },
  });
}

/** The credit TMDB's terms ask for, with its logo in its own colors. */
export function TmdbCredit({ className, also }: { className?: string; also?: string }) {
  const { t } = useTranslation(["common", "settings"]);
  return (
    <p className={className ?? "flex flex-wrap items-center gap-3 text-sm text-muted"}>
      <img src={tmdbLogo} width={96} height={12} alt={t("settings:tmdb.logo")} className="h-auto w-24 shrink-0" />
      <span>{also ? t("settings:tmdb.creditAlso", { also }) : t("settings:tmdb.credit")}</span>
    </p>
  );
}
