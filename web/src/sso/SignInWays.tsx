// The sign-in page's way in through the provider (DESIGN.md#single-sign-on,
// mockups/web/signin.html `ssoBlock`): among the ways in above the name and
// password (signin/Door `Ways`), after Tailscale's "Continue as" and before
// Tailscale's button. It's a link the page follows: nothing signs in until
// it's pressed. What the provider answered comes back in the address
// (`sso`), said in a notice above the ways in.
import { useState, type Ref } from "react";
import { useTranslation } from "react-i18next";
import { t } from "../i18n";
import { cx, Icon, Spinner, type NoticeTone } from "../ui";
import { rememberSignIn, signInAddress, useShownAgain, type Way } from "./data";
import { wayClass } from "./parts";

/** Sign in with the provider: a link, with its spinner once it's followed. */
export function ProviderLink({ way, ref, primary }: { way: Way; ref?: Ref<HTMLAnchorElement>; primary?: boolean }) {
  const { t } = useTranslation("signin");
  const [opening, setOpening] = useState(false);
  useShownAgain(() => setOpening(false));
  return (
    <a
      href={signInAddress(way.provider)}
      // The only way in (password sign-in off): the primary button.
      className={
        primary ? cx(wayClass, "border-transparent bg-primary text-on-night hover:bg-primary-hover") : wayClass
      }
      ref={ref}
      aria-disabled={opening || undefined}
      onClick={(event) => {
        if (opening) return event.preventDefault();
        // Opened in another tab or window, this page stays.
        if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return;
        rememberSignIn();
        setOpening(true);
      }}
    >
      {opening ? <Spinner /> : <Icon name="enter" className="size-5" />}
      {opening ? t("sso.opening", { name: way.name }) : t("sso.signInWith", { name: way.name })}
    </a>
  );
}

/** What the provider's answer says on the sign-in page: its tone, a first sentence and what to do. */
export function signInAnswer(
  code: string,
  name: string | undefined,
  invitation = false,
): { tone: NoticeTone; title: string; more: string } {
  const provider = name ?? t("signin:sso.yourProvider");
  switch (code) {
    case "not_linked":
      return {
        tone: "trouble",
        title: t("signin:sso.answer.notLinked", { name: provider }),
        more: t("signin:sso.answer.notLinkedMore", { name: provider }),
      };
    case "not_in_group":
      return {
        tone: "trouble",
        title: t("signin:sso.answer.notInGroup", { name: provider }),
        more: t("signin:sso.answer.notInGroupMore"),
      };
    case "denied":
      return {
        tone: "trouble",
        title: t("signin:sso.answer.denied", { name: provider }),
        more: t("signin:sso.answer.deniedMore"),
      };
    case "unreachable":
      return {
        tone: "trouble",
        title: t("signin:sso.answer.down", { name: provider }),
        more: t(invitation ? "signin:sso.answer.downMoreInvite" : "signin:sso.answer.downMore"),
      };
    case "expired":
      return { tone: "trouble", title: t("signin:sso.answer.expired"), more: t("signin:sso.answer.tryAgain") };
    case "off":
      return { tone: "trouble", title: t("signin:sso.answer.off"), more: t("signin:sso.answer.offMore") };
    case "disabled":
      return { tone: "problem", title: t("signin:sso.answer.disabled"), more: t("signin:sso.answer.disabledMore") };
    case "too_many":
      return { tone: "problem", title: t("signin:sso.answer.tooMany"), more: t("signin:sso.answer.tooManyMore") };
    default:
      return {
        tone: "problem",
        title: t("signin:sso.answer.refused", { name: provider }),
        more: t(invitation ? "signin:sso.answer.refusedMoreInvite" : "signin:sso.answer.refusedMore"),
      };
  }
}
