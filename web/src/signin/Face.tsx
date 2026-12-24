// A profile's face (DESIGN.md#menus-and-dialogs, "Who's watching?"): its
// picture, or its initial on its tone, the same wherever it shows; with a
// lock badge where switching to it asks for its PIN.
import { locale } from "../i18n";
import { initialOf, isEmoji } from "../initial";
import { cx, Icon } from "../ui";
import "./profiles.css";

const tones = ["bg-profile-sky", "bg-profile-sand", "bg-profile-heather"];

/** A profile's tone, from its id: the same as on its Account pages. */
export function toneOf(id: string): string {
  let sum = 0;
  for (const char of id) sum = (sum + char.charCodeAt(0)) % 997;
  return tones[sum % tones.length] ?? "bg-tint";
}

/** A profile's initial, for its face without a picture. */
export function initial(name: string): string {
  return initialOf(name, locale()) || "?";
}

/** Decorative: whatever holds it names the profile. Its class isn't `face`: that's a card of Cast & crew (work.css). */
export function Face(props: { id: string; name: string; picture?: string | null; lock?: boolean; className?: string }) {
  const letter = props.picture ? null : initial(props.name);
  return (
    <span
      aria-hidden="true"
      className={cx(
        "avatar relative grid shrink-0 place-items-center rounded-full font-brand font-semibold text-ink",
        letter && !isEmoji(letter) && "italic",
        !props.picture && toneOf(props.id),
        props.className,
      )}
    >
      {props.picture ? <img src={props.picture} alt="" className="size-full rounded-full object-cover" /> : letter}
      {props.lock && (
        <span className="face-lock">
          <Icon name="lock" />
        </span>
      )}
    </span>
  );
}
