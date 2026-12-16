// Signing in with Tailscale (specs/accounts.md#tailscale; DESIGN.md#single-sign-on;
// mockups/web/signin.html's ways in): what Tailscale says of this browser's
// device, asked only where the server answers (straight over its tailnet,
// with Tailscale sign-in on); a device whose person is linked offers
// "Continue as" their account first, and any other device on the tailnet
// "Sign in with Tailscale", whose answer comes once it's pressed.
import type { ReactNode, Ref } from "react";
import { useTranslation } from "react-i18next";
import { api, call, Failure } from "../api";
import type { components } from "../schema";
import { t } from "../i18n";
import { cx, Icon, Spinner } from "../ui";
import { Face } from "./Face";

export type TailscaleDevice = components["schemas"]["TailscaleDeviceView"];

/**
 * What Tailscale says of this device: none when Tailscale sign-in is off,
 * the server can't ask it, or it can't be reached. Asked once a page, as
 * the server asks `tailscaled` each time.
 */
export const tailscaleDeviceQuery = {
  queryKey: ["tailscale", "device"],
  queryFn: async (): Promise<TailscaleDevice | null> => {
    try {
      return await call(api.POST("/api/v1/auth/tailscale/device"));
    } catch (error) {
      if (error instanceof Failure) return null;
      throw error;
    }
  },
  retry: false,
  staleTime: 60_000,
  refetchOnWindowFocus: false,
};

/** Whether a refusal is Tailscale's: the device can't sign in, or be linked, with it. */
export function isTailscaleRefusal(error: unknown): error is Failure {
  return (
    error instanceof Failure &&
    error.status === 409 &&
    !!error.reason &&
    (error.reason.startsWith("tailscale_") || error.reason === "linked_elsewhere")
  );
}

/** What to do after Tailscale said no on the sign-in page: the server's words say why. */
export function nextAfter(error: Failure): string | undefined {
  if (error.reason === "tailscale_not_linked") return t("signin:tailscale.linkAfter");
  if (["tailscale_tagged", "tailscale_shared_in", "tailscale_routes"].includes(error.reason ?? ""))
    return t("signin:tailscale.anotherWay");
  return undefined;
}

/** The ways in above the name and password, and the line between them; nothing without any. */
export function Ways({ children }: { children: ReactNode[] }) {
  const { t } = useTranslation("signin");
  if (!children.some(Boolean)) return null;
  return (
    <>
      <div className="mt-5 grid gap-3">{children}</div>
      <p className="mt-6 flex items-center gap-3 text-sm text-muted before:h-px before:flex-1 before:bg-line after:h-px after:flex-1 after:bg-line">
        {t("or")}
      </p>
    </>
  );
}

const way =
  "flex min-h-12 w-full items-center justify-center gap-2.5 rounded-full border border-line-control bg-raised px-6 text-base font-semibold text-ink hover:bg-well aria-disabled:cursor-default aria-disabled:opacity-60";

/** "Sign in with Tailscale", or "Join as … with Tailscale": the answer comes once it's pressed. */
export function TailscaleButton(props: { label: string; busy: string | false; onClick: () => void }) {
  return (
    <button
      type="button"
      className={cx(way, "cursor-pointer")}
      aria-disabled={props.busy ? true : undefined}
      aria-busy={props.busy ? true : undefined}
      onClick={() => !props.busy && props.onClick()}
    >
      {props.busy ? <Spinner /> : <Icon name="tailnet" className="size-[18px]" />}
      {props.busy || props.label}
    </button>
  );
}

/** "Continue as Simon", with their face and the Tailscale user under it: one click in. */
export function ContinueAs(props: {
  device: TailscaleDevice & { account: NonNullable<TailscaleDevice["account"]> };
  busy: boolean;
  onClick: () => void;
  ref?: Ref<HTMLButtonElement>;
}) {
  const { t } = useTranslation("signin");
  const { account, login } = props.device;
  return (
    <button
      ref={props.ref}
      type="button"
      aria-disabled={props.busy || undefined}
      aria-busy={props.busy || undefined}
      onClick={() => !props.busy && props.onClick()}
      className="flex min-h-16 w-full cursor-pointer items-center gap-3.5 rounded-lg bg-primary py-2.5 pr-5 pl-2.5 text-left text-on-night hover:bg-primary-hover aria-disabled:cursor-default aria-disabled:opacity-80"
    >
      {props.busy ? (
        <span className="grid size-11 shrink-0 place-items-center">
          <Spinner />
        </span>
      ) : (
        <Face id={account.profile} name={account.name} className="text-xl size-11" />
      )}
      <span className="grid min-w-0 gap-0.5">
        <span className="text-base font-semibold [overflow-wrap:anywhere]">
          {props.busy ? t("signingIn") : t("tailscale.continueAs", { name: account.name })}
        </span>
        {login && (
          <small className="truncate text-sm text-[color-mix(in_srgb,var(--color-on-night)_82%,transparent)]">
            {t("tailscale.user", { login })}
          </small>
        )}
      </span>
    </button>
  );
}

/** Signs in with Tailscale: the server asks `tailscaled` who this device is. */
export function signInWithTailscale(_: void) {
  return call(api.POST("/api/v1/auth/tailscale/sign-in"));
}
