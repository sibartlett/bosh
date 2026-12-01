// Stopping a session (DESIGN.md#activity, Stopping): "Stop Priya's Slow
// Horses?", a message for them as radio rows (none, three ready ones, or
// their own words up to 200 characters), a hint on whether the device
// shows it, and Stop, primary: pressing play undoes it. A failure stays in
// the dialog, and the button says Try again.
import { useId, useState, type FormEvent } from "react";
import { useTranslation } from "react-i18next";
import { api, call, Failure } from "../api";
import { Button, Dialog, Notice, controlClass, cx } from "../ui";
import { appWithoutVersion, deviceName, type Session } from "./data";

/** The longest message, in characters, as the server takes it. */
export const MESSAGE_AT_MOST = 200;

const PRESETS = ["restarting", "stream", "bed"] as const;
type Choice = "none" | (typeof PRESETS)[number] | "own";

/** What a stop did, for the page's done notice. */
export interface Stopped {
  session: Session;
  words: string;
}

export function StopDialog(props: { session: Session; onClose: () => void; onStopped: (stopped: Stopped) => void }) {
  const { session } = props;
  const { t } = useTranslation("activity");
  const id = useId();
  const [choice, setChoice] = useState<Choice>("none");
  const [own, setOwn] = useState("");
  const [busy, setBusy] = useState(false);
  const [problem, setProblem] = useState<string | null>(null);
  const who = session.profile.name;
  const title = session.work.show ?? session.work.title;
  const device = deviceName(session);
  // Cast devices show no message: the choice is left out, and none is sent.
  const takesMessage = session.device.kind === "browser" || session.device.kind === "jellyfin";
  const message = !takesMessage
    ? ""
    : choice === "own"
      ? own.trim()
      : choice === "none"
        ? ""
        : t(`stop.presets.${choice}`);
  const left = MESSAGE_AT_MOST - [...own].length;

  const submit = async (event: FormEvent) => {
    event.preventDefault();
    if (busy) return;
    setBusy(true);
    setProblem(null);
    try {
      await call(
        api.POST("/api/v1/activity/sessions/{id}/stop", {
          params: { path: { id: session.id } },
          body: message ? { message } : {},
        }),
      );
      const words = message
        ? t("stop.doneWith", { title, device, name: who, message })
        : t("stop.done", { title, device });
      props.onStopped({ session, words });
    } catch (error) {
      // Gone meanwhile: what was asked for has happened.
      if (error instanceof Failure && error.status === 404) {
        props.onStopped({ session, words: t("stop.gone", { title }) });
        return;
      }
      setProblem(error instanceof Error ? error.message : String(error));
      setBusy(false);
    }
  };

  const hint =
    session.device.kind === "browser"
      ? t("stop.shows.browser", { name: who })
      : session.device.kind === "jellyfin"
        ? t("stop.shows.app", { app: appWithoutVersion(session) })
        : t("stop.shows.cast", { device });
  return (
    <Dialog
      open
      onClose={props.onClose}
      title={t("stop.title", { name: who, title })}
      description={t("stop.lede", { device, name: who })}
    >
      <form id={`${id}-form`} noValidate onSubmit={(event) => void submit(event)} className="flex flex-col gap-3">
        {takesMessage && (
          <fieldset className="flex flex-col gap-1">
            <legend className="mb-1 text-base font-semibold text-ink">{t("stop.messageFor", { name: who })}</legend>
            {(["none", ...PRESETS, "own"] as const).map((value) => (
              <label key={value} className="flex min-h-11 cursor-pointer items-center gap-3">
                <input
                  type="radio"
                  name={`${id}-message`}
                  value={value}
                  className="size-5 accent-primary"
                  checked={choice === value}
                  autoFocus={value === "none"}
                  onChange={() => setChoice(value)}
                />
                <span className="text-md text-ink">
                  {value === "none" ? t("stop.none") : value === "own" ? t("stop.own") : t(`stop.presets.${value}`)}
                </span>
              </label>
            ))}
          </fieldset>
        )}
        {takesMessage && choice === "own" && (
          <div className="flex flex-col gap-1">
            <label htmlFor={`${id}-own`} className="text-sm font-semibold text-ink">
              {t("stop.field")}
            </label>
            <textarea
              id={`${id}-own`}
              rows={2}
              maxLength={MESSAGE_AT_MOST}
              value={own}
              autoFocus
              aria-describedby={`${id}-own-hint`}
              onChange={(event) => setOwn(event.target.value)}
              className={cx(controlClass, "h-auto min-h-20 py-2")}
            />
            <p id={`${id}-own-hint`} className="text-sm text-muted">
              {own ? t("stop.left", { count: Math.max(0, left) }) : t("stop.hint", { count: MESSAGE_AT_MOST })}
            </p>
          </div>
        )}
        <p className="text-sm text-muted">{hint}</p>
        {problem && <Notice tone="problem" alert title={problem} />}
      </form>
      <div className="flex flex-wrap justify-end gap-3">
        <Button kind="quiet" onClick={props.onClose}>
          {t("stop.cancel")}
        </Button>
        <Button kind="primary" type="submit" form={`${id}-form`} icon="stop" busy={busy && t("stop.stopping")}>
          {problem ? t("stop.tryAgain") : t("stop.go", { title })}
        </Button>
      </div>
    </Dialog>
  );
}
