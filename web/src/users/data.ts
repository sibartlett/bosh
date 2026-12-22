// What Settings → Users asks the server (specs/accounts.md): the
// household's accounts and their profiles, an account's sessions, and
// invitations. All of it is administrators': Settings opens for no one
// else.
import type { Me } from "../api";
import { api, ASKS, call } from "../api";
import type { Account, Profile } from "../account/data";

export type Invitation = import("../schema").components["schemas"]["InvitationView"];
export type InvitationLimits = import("../schema").components["schemas"]["InvitationLimitsView"];

export const accountsQuery = {
  queryKey: ["accounts"],
  queryFn: () => call(api.GET("/api/v1/accounts")),
};

/**
 * The accounts, asked for by the person away from Settings (a collection's
 * "See as"): a lapsed confirmation asks for the password, as administration
 * they're doing. Asked again by itself, the query's own read doesn't ask.
 */
export const askedAccountsQuery = {
  ...accountsQuery,
  queryFn: () => call(api.GET("/api/v1/accounts", { headers: { [ASKS]: "1" } })),
};

export function oneAccountQuery(id: string) {
  return {
    queryKey: ["accounts", id],
    queryFn: () => call(api.GET("/api/v1/accounts/{id}", { params: { path: { id } } })),
  };
}

/** An account's links to sign-in providers (its Tailscale user's among them). */
export function accountLinksQuery(id: string) {
  return {
    queryKey: ["accounts", id, "links"],
    queryFn: () => call(api.GET("/api/v1/accounts/{id}/links", { params: { path: { id } } })),
  };
}

/** Signing in with Tailscale, as Bosh reaches `tailscaled`. */
export const tailscaleSettingsQuery = {
  queryKey: ["sign-in", "tailscale"],
  queryFn: () => call(api.GET("/api/v1/sign-in/providers/tailscale")),
};

export function accountSessionsQuery(id: string) {
  return {
    queryKey: ["accounts", id, "sessions"],
    queryFn: () => call(api.GET("/api/v1/accounts/{id}/sessions", { params: { path: { id } } })),
  };
}

export const invitationsQuery = {
  gcTime: 0,
  queryKey: ["invitations"],
  queryFn: () => call(api.GET("/api/v1/invitations")),
};

/** An account's main profile: the first. */
export function mainOf(account: Account): Profile | undefined {
  return account.profiles.find((p) => p.main) ?? account.profiles[0];
}

/** The name an account goes by: its main profile's, else its sign-in name. */
export function nameOf(account: Account): string {
  return mainOf(account)?.name ?? account.name;
}

/** Whether the person signed in is the owner. */
export function isOwner(me: Me): boolean {
  return me.profile.role === "owner";
}

/** Whether an account holds an administrator (or the owner): only the owner manages it then. */
export function holdsAdmin(account: Account): boolean {
  return account.profiles.some((p) => p.role !== "member");
}

/** Whether the person signed in may manage an account: rename, disable, delete, set its password, end its sessions. */
export function mayManage(me: Me, account: Account): boolean {
  return isOwner(me) || !holdsAdmin(account);
}

/**
 * Whether the person signed in sees an account's sessions, and when it was
 * last seen: the owner's and administrators' accounts are the owner's alone
 * to see (#156), one's own always. The server leaves `last_seen` out, and
 * answers the sessions as not there, to anyone else.
 */
export function seesSessions(me: Me, account: Account): boolean {
  return account.id === me.account.id || mayManage(me, account);
}

/** The owner's name, from the accounts, where they're known. */
export function ownerName(accounts: readonly Account[] | undefined): string | null {
  for (const account of accounts ?? []) {
    const owner = account.profiles.find((p) => p.role === "owner");
    if (owner) return owner.name;
  }
  return null;
}

/** Where the list puts an account: the owner, administrators, members, then those disabled; by name within each. */
export function rank(account: Account): number {
  if (account.disabled) return 3;
  const role = mainOf(account)?.role;
  return role === "owner" ? 0 : role === "administrator" ? 1 : 2;
}

/** The ways the list can be cut: three segments, and two in More. */
export type Filter = "all" | "admins" | "no-two-step" | "away" | "disabled";

export function passes(account: Account, filter: Filter): boolean {
  switch (filter) {
    case "all":
      return true;
    case "admins":
      return !account.disabled && mainOf(account)?.role !== "member";
    case "no-two-step":
      // Those a password alone signs in: through the provider, its own second step applies; a
      // passkey that works is a second step.
      return !account.disabled && account.password && !account.has_second_step;
    case "away":
      return !account.disabled && !account.home;
    case "disabled":
      return Boolean(account.disabled);
  }
}

/**
 * A password to give someone, which they change at their first sign-in:
 * four groups of four, without letters and digits that look alike.
 */
export function newPassword(): string {
  const alphabet = "abcdefghjkmnpqrstuvwxyz23456789";
  const bytes = new Uint8Array(16);
  globalThis.crypto.getRandomValues(bytes);
  const chars = [...bytes].map((b) => alphabet[b % alphabet.length]);
  return [0, 4, 8, 12].map((i) => chars.slice(i, i + 4).join("")).join("-");
}
