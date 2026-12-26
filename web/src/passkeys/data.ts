// What passkeys ask the server, and where they work
// (specs/accounts.md#passkeys; DESIGN.md#signing-in-safely).
import { useQuery } from "@tanstack/react-query";
import { useRef } from "react";
import { api, call, Failure, wasUnsent } from "../api";
import { SWITCHED } from "../askedAs";
import { t } from "../i18n";
import type { components } from "../schema";
import { signInOptionsQuery } from "../twoStep/data";
import { askPasskey, browserHasPasskeys } from "./webauthn";

export type OwnPasskeys = components["schemas"]["OwnPasskeysView"];
export type Passkey = components["schemas"]["PasskeyInfo"];
type PasskeysHere = components["schemas"]["PasskeysHere"];

/** The most passkeys an account has, until the server says. */
export const PASSKEYS_AT_MOST = 10;

/** The account's passkeys, for its main profile. */
export const ownPasskeysQuery = {
  queryKey: ["account", "passkeys"],
  queryFn: () => call(api.GET("/api/v1/account/passkeys")),
};

/** Whether `host` is an IP address, which passkeys never work at. */
function ipAddress(host: string): boolean {
  return /^\d{1,3}(\.\d{1,3}){3}$/.test(host) || host.startsWith("[") || host.includes(":");
}

/** Whether this page is at a plain `http://` address, or an IP address, where passkeys never work. */
function plainPage(): boolean {
  const page = globalThis.location;
  return !page || page.protocol !== "https:" || ipAddress(page.hostname);
}

/**
 * Where passkeys work, from this page: `usable` here, or why not, with the
 * address to open instead. `plain` at a plain `http://` address, where the
 * pages that offer passkeys link to their address instead (`OpenAt`).
 * `null` until the server says.
 */
function passkeysWhere(where: PasskeysHere | null | undefined): {
  usable: boolean;
  why: string | null;
  plain: boolean;
} {
  if (!where) return { usable: false, why: t("signin:passkeys.notSetUp"), plain: plainPage() };
  const page = globalThis.location;
  // The server may not know the address the page was opened at (a proxy
  // that doesn't pass it on); the page itself does.
  const atIt = where.here || (page?.origin === where.address && globalThis.isSecureContext === true);
  if (atIt && browserHasPasskeys()) return { usable: true, why: null, plain: false };
  const plain = plainPage();
  return {
    usable: false,
    plain,
    why: plain
      ? t("signin:passkeys.openThere", { address: where.address })
      : t("signin:passkeys.belongElsewhere", { name: where.name }),
  };
}

/** Where passkeys work, as the public sign-in options say: `null` while they're read. */
export function usePasskeysWhere(enabled = true) {
  const options = useQuery({ ...signInOptionsQuery, enabled });
  if (options.isPending) return null;
  return { ...passkeysWhere(options.data?.passkeys), where: options.data?.passkeys ?? null };
}

/**
 * One of the account's passkeys, confirming it's the person in this
 * session: the server's challenge, then the browser's answer to send with
 * the change (`passkey`).
 */
export async function provePasskey(signal?: AbortSignal): Promise<Record<string, unknown>> {
  const options = await call(api.POST("/api/v1/account/passkeys/challenge"));
  return askPasskey(options, { signal });
}

/** The account's passkeys that work (made at the name passkeys belong to). */
export function working(own: OwnPasskeys | undefined): Passkey[] {
  return own?.passkeys.filter((p) => p.works) ?? [];
}

export const renamePasskey = (id: string, name: string) =>
  call(api.PATCH("/api/v1/account/passkeys/{id}", { params: { path: { id } }, body: { name } }));

/**
 * Passkeys sent to be added whose answers were lost: `note` the browser's
 * id of each. `added` is the one the server has all the same, `named` as it
 * is by now, or none, and whether it's the `only` one that works; ask it
 * before sending one, too. It fails where the list can't be read, as it
 * isn't known then.
 */
export function useUnanswered() {
  const sent = useRef<string[]>([]);
  return {
    any: () => sent.current.length > 0,
    note: (credential: string) => void sent.current.push(credential),
    added: async (named: string): Promise<{ passkey: Passkey; only: boolean } | null> => {
      if (!sent.current.length) return null;
      // Asked now, not joined to a read on its way since before it was sent.
      const own = await ownPasskeysQuery.queryFn();
      const passkey = own.passkeys.find((p) => sent.current.includes(p.credential));
      if (!passkey) return null;
      const only = working(own).length === 1;
      if (passkey.name === named) return { passkey, only };
      // It's added whatever comes of its name, which the list can change.
      const name = await renamePasskey(passkey.id, named).then(
        () => named,
        () => passkey.name,
      );
      return { passkey: { ...passkey, name }, only };
    },
  };
}

/**
 * Whether a passkey asked to be added wasn't, as the server answered or as
 * it was never sent, so the browser may forget it. Not one whose answer
 * was lost, or came once the page had another profile: it may have been.
 */
export const turnedDown = (error: unknown) =>
  wasUnsent(error) ||
  (error instanceof Failure && error.status >= 400 && error.status < 500 && error.code !== SWITCHED);
