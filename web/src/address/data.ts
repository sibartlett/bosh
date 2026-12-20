// Bosh's address (specs/remote.md#one-address): the two addresses as every
// signed-in page knows them (the one at home and away, and the one on this
// network). What Settings → Network → Address asks is settings/address's.
import { useQuery } from "@tanstack/react-query";
import { isAdmin, type Me } from "../api";
import { meQuery } from "../signin/session";

/** Bosh's address and the address on this network, as who's signed in knows them. */
export interface Addresses {
  /** Bosh's address: `https://bosh.example.com`. */
  main: string | null;
  /** The address on this network: `http://192.168.1.10:2674`. */
  local: string | null;
}

/** The addresses from who's signed in: the server's word, else this page's own when it's plain HTTP. */
export function addressesOf(me: Me | undefined): Addresses {
  const main = me?.server?.address ?? null;
  const page = globalThis.location;
  const plainHere = page?.protocol === "http:" && page.origin !== main ? page.origin : null;
  return { main, local: me?.server?.local ?? plainHere };
}

/** The addresses, from who's signed in (only read: the pages ask who's signed in). */
export function useAddresses(): Addresses & { admin: boolean } {
  const me = useQuery({ ...meQuery, enabled: false }).data;
  return { ...addressesOf(me), admin: isAdmin(me) };
}

/** This page, opened at `main` (Bosh's address): the same path, query and fragment. */
export function sameAt(main: string): string {
  const page = globalThis.location;
  return `${main.replace(/\/$/, "")}${page?.pathname ?? "/"}${page?.search ?? ""}${page?.hash ?? ""}`;
}

/** A name without its scheme: `bosh.example.com`. */
export const bare = (url: string) => url.replace(/^https?:\/\//, "").replace(/\/$/, "");
