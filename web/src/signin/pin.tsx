// A profile's PIN, asked on switching to it where the server says so
// (accounts.md#pins, #switching-profile): never from the account's main
// profile, and resting after too many wrong ones. The field takes 4 to 6
// digits, typed or from the number pad, which a remote's arrows reach too.
// The same on "Who's watching?" and in the user menu (DESIGN.md#menus-and-dialogs).
import { useEffect, useId, useRef, useState, type FormEvent, type RefObject } from "react";
import { useTranslation } from "react-i18next";
import { Failure, tryAgainIn, type Me } from "../api";
import { t } from "../i18n";
import { cx, Icon } from "../ui";
import { useSwitchProfile } from "./session";

/** Why a switch was refused, as the PIN's screens say it. */
export type PinRefusal =
  | { kind: "wrong" }
  /** Too many wrong PINs: it rests until then. */
  | { kind: "resting"; until: number }
  /** Too many wrong in a row: it stays off until it's set again. */
  | { kind: "stopped" }
  /** It asks for its PIN after all. */
  | { kind: "needed" }
  /** Not a profile of the account (anymore). */
  | { kind: "gone" }
  | { kind: "other"; message: string };

export function pinRefusal(error: Error): PinRefusal {
  if (!(error instanceof Failure)) return { kind: "other", message: error.message };
  if (error.code === "wrong_pin") return { kind: "wrong" };
  if (error.status === 429 && error.retryAfter) return { kind: "resting", until: Date.now() + error.retryAfter * 1000 };
  if (error.code === "pin_locked") return { kind: "stopped" };
  if (error.code === "pin_needed") return { kind: "needed" };
  if (error.status === 404) return { kind: "gone" };
  return { kind: "other", message: error.message };
}

/**
 * What a switch refused without its PIN being typed says, where no PIN
 * screen shows it: the household changed since the faces were shown.
 */
export function refusedWords(refusal: PinRefusal, name: string): { title: string; more?: string } | null {
  switch (refusal.kind) {
    case "stopped":
      return { title: t("profiles:pin.stoppedTitle", { name }), more: t("profiles:pin.stopped") };
    case "resting":
      return {
        title: t("profiles:pin.restingTitle", { name }),
        more: `${t("profiles:pin.resting")} ${restingFor(refusal.until)}`,
      };
    case "gone":
      return { title: t("profiles:pin.gone") };
    case "other":
      return { title: refusal.message };
    default:
      return null;
  }
}

/**
 * Focus to the PIN field for typing on: not on a touch screen, whose
 * keyboard would cover the number pad (a TV's opens only on OK). Whether
 * it went there.
 */
export function typeFocus(field: HTMLInputElement | null): boolean {
  const typing =
    document.documentElement.classList.contains("tv") || (globalThis.matchMedia?.("(pointer: fine)").matches ?? true);
  if (typing && field) field.focus();
  return typing && !!field;
}

/** How long a resting PIN still rests, said: "Try again in 14 minutes." */
export function restingFor(until: number): string {
  return tryAgainIn(Math.max(1, Math.ceil((until - Date.now()) / 1000)));
}

/**
 * Switching to `profile` with its PIN: the digits typed, what's wrong
 * with them, and whether it rests (until when) or has stopped.
 */
export function usePinSwitch(profile: string, done: (me: Me) => void) {
  const { t } = useTranslation("profiles");
  const [pin, setPin] = useState("");
  const [short, setShort] = useState(false);
  const input = useRef<HTMLInputElement>(null);
  const switching = useSwitchProfile(done);
  const refusal = switching.error ? pinRefusal(switching.error) : null;
  const [restingUntil, setRestingUntil] = useState<number | null>(null);
  useEffect(() => {
    if (!refusal) return;
    // A wrong PIN is cleared, for the next try.
    if (refusal.kind === "wrong") {
      setPin("");
      typeFocus(input.current);
    }
    if (refusal.kind === "resting") setRestingUntil(refusal.until);
    // Once for each answer.
  }, [switching.error]);
  useEffect(() => {
    if (restingUntil === null) return;
    // Rested: the field is back.
    const wait = setTimeout(
      () => {
        setRestingUntil(null);
        switching.reset();
      },
      Math.max(0, restingUntil - Date.now()),
    );
    return () => clearTimeout(wait);
    // The mutation's reset is stable.
  }, [restingUntil]);
  const submit = (event: FormEvent) => {
    event.preventDefault();
    if (switching.isPending || restingUntil !== null) return;
    if (!/^\d{4,6}$/.test(pin)) {
      setShort(true);
      typeFocus(input.current);
      return;
    }
    setShort(false);
    switching.mutate({ profile, pin });
  };
  const error = short
    ? t("pin.enter")
    : refusal?.kind === "wrong"
      ? t("pin.wrong")
      : refusal?.kind === "other"
        ? refusal.message
        : refusal?.kind === "gone"
          ? t("pin.gone")
          : undefined;
  return {
    pin,
    setPin: (next: string) => {
      setPin(next);
      setShort(false);
    },
    input,
    submit,
    error,
    resting: restingUntil,
    stopped: refusal?.kind === "stopped",
    pending: switching.isPending,
  };
}

/** Only digits, at most six. */
function digits(typed: string): string {
  return typed.replace(/\D/g, "").slice(0, 6);
}

const keys = ["1", "2", "3", "4", "5", "6", "7", "8", "9", "", "0", "erase"] as const;

/** The PIN field, its hint or error under it, and the number pad. */
export function PinPad(props: {
  value: string;
  onChange: (value: string) => void;
  /** The heading that names it ("Alex's PIN"), where there's no label of its own. */
  labelledBy?: string;
  /** Its own visible label. */
  label?: string;
  error?: string;
  inputRef: RefObject<HTMLInputElement | null>;
  readOnly?: boolean;
  /** The menu's smaller pad, or the page's. */
  size: "menu" | "page";
  /** Where typing starts as it shows. */
  autoFocus?: boolean;
}) {
  const { t } = useTranslation("profiles");
  const id = useId();
  const note = useId();
  useEffect(() => {
    if (props.autoFocus) typeFocus(props.inputRef.current);
  }, []);
  const press = (key: (typeof keys)[number]) => {
    if (props.readOnly) return;
    props.onChange(key === "erase" ? props.value.slice(0, -1) : digits(props.value + key));
    // Back to the field for typing on; a touch screen keeps its keyboard away.
    typeFocus(props.inputRef.current);
  };
  return (
    <div className={cx("pin-pad", props.size === "menu" ? "pin-menu" : "pin-page")}>
      {props.label && (
        <label htmlFor={id} className="mb-1.5 block text-sm font-semibold text-ink">
          {props.label}
        </label>
      )}
      <input
        ref={props.inputRef}
        id={id}
        className="pin-input"
        type="password"
        inputMode="numeric"
        pattern="[0-9]*"
        maxLength={6}
        autoComplete="off"
        aria-labelledby={props.labelledBy}
        aria-describedby={note}
        aria-invalid={props.error ? true : undefined}
        readOnly={props.readOnly}
        value={props.value}
        onChange={(event) => props.onChange(digits(event.target.value))}
      />
      <p id={note} className={cx("pin-note", props.error && "pin-error")}>
        {/* Always in the page, so an error filled into it is heard. */}
        <span role="alert" className="contents">
          {props.error && (
            <>
              <Icon name="alert" className="size-4 shrink-0" />
              {props.error}
            </>
          )}
        </span>
        {!props.error && t("pin.hint")}
      </p>
      <div className="pin-keys" role="group" aria-label={t("pin.pad")}>
        {keys.map((key, i) =>
          key === "" ? (
            <span key={i} />
          ) : (
            <button
              key={key}
              type="button"
              tabIndex={-1}
              className={cx("pin-key", key === "erase" && "pin-erase")}
              aria-label={key === "erase" ? t("pin.erase") : undefined}
              onClick={() => press(key)}
            >
              {key === "erase" ? <Icon name="erase" /> : key}
            </button>
          ),
        )}
      </div>
    </div>
  );
}
