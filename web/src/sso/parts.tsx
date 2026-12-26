// What single sign-on's pages share (DESIGN.md#single-sign-on): the "or"
// rule above confirming through the provider, a way in's look, a picture of
// the provider's button, and an unlink's offer to sign out the browsers the
// link signed in.
import { useTranslation } from "react-i18next";
import { CheckRow, cx, Icon } from "../ui";

/** The rule between the password and confirming through the provider. */
export function OrRule({ className }: { className?: string }) {
  const { t } = useTranslation("signin");
  return (
    <p
      className={cx(
        "flex items-center gap-3 text-sm text-muted before:h-px before:flex-1 before:bg-line before:content-[''] after:h-px after:flex-1 after:bg-line after:content-['']",
        className,
      )}
    >
      {t("or")}
    </p>
  );
}

/** A way in's look: secondary, full width at every size. */
const wayShape =
  "inline-flex min-h-12 w-full cursor-pointer items-center justify-center gap-2 rounded-full border px-6 text-base font-semibold no-underline transition-colors duration-150 aria-disabled:cursor-default aria-disabled:opacity-60";
export const wayClass = `${wayShape} border-line-control bg-raised text-ink hover:bg-well`;
/** The only way in (password sign-in off): the primary button. */
export const primaryWayClass = `${wayShape} border-transparent bg-primary text-on-night hover:bg-primary-hover`;

/** The provider's button as the sign-in page draws it, small: a picture of it, not a button. */
export function ButtonPicture({ name, dashed }: { name: string; dashed?: boolean }) {
  const { t } = useTranslation("signin");
  return (
    <span
      aria-hidden="true"
      className={cx(
        "inline-flex items-center gap-2 rounded-full border border-line-control px-3.5 py-1 align-middle text-sm font-medium whitespace-nowrap text-ink",
        dashed ? "border-dashed bg-transparent" : "bg-raised",
      )}
    >
      <Icon name="enter" className="size-4" />
      {t("sso.signInWith", { name })}
    </span>
  );
}

/**
 * Unlinking's offer, unticked: sign out the browsers the link signed in.
 * `name` names the account when it isn't the viewer's own.
 */
export function SignOutToo(props: {
  count: number;
  name?: string;
  checked: boolean;
  /** Sent as it is. */
  off?: boolean;
  onChange: (checked: boolean) => void;
}) {
  const { t } = useTranslation("signin");
  if (props.count < 1) return null;
  return (
    <CheckRow
      label={
        props.name === undefined
          ? t("sso.unlink.ownBrowsers", { count: props.count })
          : t("sso.unlink.browsers", { count: props.count })
      }
      hint={props.name === undefined ? t("sso.unlink.thisStays") : t("sso.unlink.otherwise", { name: props.name })}
      checked={props.checked}
      off={props.off}
      onChange={props.onChange}
      className="text-left"
    />
  );
}
