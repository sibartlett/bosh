// The browser's passkeys (WebAuthn; specs/accounts.md#passkeys): the
// server's options, as JSON, turned into what `navigator.credentials` takes,
// and the browser's answer turned back into JSON for the server. Binary
// fields go both ways as base64url.

import { movedOnFrom, noteIfMovedOn, profileNow } from "../askedAs";

type Json = Record<string, unknown>;

/** base64url (or base64) text as bytes. */
function bytes(text: string): Uint8Array<ArrayBuffer> {
  const plain = text.replace(/-/g, "+").replace(/_/g, "/").replace(/=+$/, "");
  const binary = atob(plain + "=".repeat((4 - (plain.length % 4)) % 4));
  const out = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i++) out[i] = binary.charCodeAt(i);
  return out;
}

/** Bytes as base64url, unpadded. */
function text(buffer: ArrayBuffer | null): string | null {
  if (!buffer) return null;
  let binary = "";
  for (const byte of new Uint8Array(buffer)) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
}

/** A list of credentials the options name, with their ids as bytes. */
function credentials(list: unknown): PublicKeyCredentialDescriptor[] | undefined {
  if (!Array.isArray(list)) return undefined;
  return list.map((c: Json) => ({ ...c, id: bytes(String(c.id)) }) as unknown as PublicKeyCredentialDescriptor);
}

/** The options' `publicKey`, whichever way the server sent them. */
function publicKeyOf(options: unknown): Json {
  const o = (options ?? {}) as Json;
  return (o.publicKey ?? o) as Json;
}

/** Whether this browser makes and uses passkeys on this page: a secure page, with WebAuthn. */
export function browserHasPasskeys(): boolean {
  return typeof window !== "undefined" && window.isSecureContext && typeof window.PublicKeyCredential === "function";
}

/** Whether the browser offers saved passkeys as a field is focused (`autocomplete="… webauthn"`). */
export async function autofillOffered(): Promise<boolean> {
  if (!browserHasPasskeys()) return false;
  const pkc = window.PublicKeyCredential as unknown as { isConditionalMediationAvailable?: () => Promise<boolean> };
  try {
    return (await pkc.isConditionalMediationAvailable?.()) === true;
  } catch {
    return false;
  }
}

/**
 * What the browser's own window gives, for the profile that opened it: with
 * another on the page by then (switched in another tab), as if it was
 * closed, so nothing's sent with it as the next profile's. `saves`: what it
 * gives was to be saved, so that it wasn't is said.
 */
async function stillTheirs<T>(ask: () => Promise<T>, saves = false): Promise<T> {
  const profile = profileNow();
  const given = await ask();
  if (!movedOnFrom(profile)) return given;
  if (saves) noteIfMovedOn(profile);
  throw new DOMException("", "AbortError");
}

/**
 * Makes a passkey, as `navigator.credentials.create` with the server's
 * options (`POST /account/passkeys/options`): the browser's answer, as JSON.
 */
export async function makePasskey(options: unknown): Promise<Json> {
  const key = publicKeyOf(options);
  const user = key.user as Json;
  const publicKey = {
    ...key,
    challenge: bytes(String(key.challenge)),
    user: { ...user, id: bytes(String(user.id)) },
    excludeCredentials: credentials(key.excludeCredentials),
  } as unknown as PublicKeyCredentialCreationOptions;
  const made = (await stillTheirs(
    () => navigator.credentials.create({ publicKey }),
    true,
  )) as PublicKeyCredential | null;
  if (!made) throw new DOMException("", "NotAllowedError");
  const response = made.response as AuthenticatorAttestationResponse;
  return {
    id: made.id,
    rawId: text(made.rawId),
    type: made.type,
    response: {
      attestationObject: text(response.attestationObject),
      clientDataJSON: text(response.clientDataJSON),
      transports: response.getTransports?.() ?? undefined,
    },
    extensions: made.getClientExtensionResults?.() ?? {},
  };
}

/**
 * Uses a passkey, as `navigator.credentials.get` with the server's options:
 * the browser's answer, as JSON. `conditional` offers saved passkeys as the
 * name field is focused, until `signal` aborts it.
 */
export async function askPasskey(options: unknown, how: { conditional?: boolean; signal?: AbortSignal } = {}) {
  const key = publicKeyOf(options);
  const publicKey = {
    ...key,
    challenge: bytes(String(key.challenge)),
    allowCredentials: credentials(key.allowCredentials),
  } as unknown as PublicKeyCredentialRequestOptions;
  const used = (await stillTheirs(() =>
    navigator.credentials.get({
      publicKey,
      signal: how.signal,
      ...(how.conditional ? { mediation: "conditional" as CredentialMediationRequirement } : {}),
    }),
  )) as PublicKeyCredential | null;
  if (!used) throw new DOMException("", "NotAllowedError");
  const response = used.response as AuthenticatorAssertionResponse;
  return {
    id: used.id,
    rawId: text(used.rawId),
    type: used.type,
    response: {
      authenticatorData: text(response.authenticatorData),
      clientDataJSON: text(response.clientDataJSON),
      signature: text(response.signature),
      userHandle: text(response.userHandle),
    },
    extensions: used.getClientExtensionResults?.() ?? {},
  } as Json;
}

/** Whether the browser's window was closed, timed out or was stopped: nothing to say but "none used". */
export function canceled(error: unknown): boolean {
  return error instanceof DOMException && (error.name === "NotAllowedError" || error.name === "AbortError");
}
