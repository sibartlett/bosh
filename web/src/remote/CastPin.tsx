// Pairing with an AirPlay device that wants a PIN (specs/casting.md#airplay-pairing),
// where Play to it was refused with `pairing_needed`: the device shows a
// PIN when asked, the person types it, and Play is sent again. The pairing
// is the server's, for every cast after.
import { useState, type FormEvent } from "react";
import { api, call, Failure } from "../api";
import { Button, Field } from "../ui";

export function CastPin(props: { target: { id: string; name: string }; onPaired: () => void; onCancel: () => void }) {
  const [pin, setPin] = useState("");
  const [shown, setShown] = useState(false);
  const [busy, setBusy] = useState<"" | "showing" | "pairing">("");
  const [problem, setProblem] = useState("");
  const path = { params: { path: { id: props.target.id } } };
  const show = async () => {
    setBusy("showing");
    setProblem("");
    try {
      await call(api.POST("/api/v1/cast/devices/{id}/pin", path));
      setShown(true);
    } catch (failed) {
      setProblem((failed as Error).message);
    } finally {
      setBusy("");
    }
  };
  const pair = async (event: FormEvent) => {
    event.preventDefault();
    const typed = pin.trim();
    if (!typed) {
      setProblem("Type the PIN the TV shows.");
      return;
    }
    setBusy("pairing");
    setProblem("");
    try {
      await call(api.POST("/api/v1/cast/devices/{id}/pairing", { ...path, body: { pin: typed } }));
      props.onPaired();
    } catch (failed) {
      setPin("");
      setProblem(failed instanceof Failure && failed.fields.pin ? failed.fields.pin : (failed as Error).message);
    } finally {
      setBusy("");
    }
  };
  return (
    <form onSubmit={pair} noValidate aria-label={`Pair with ${props.target.name}`} className="mt-3 flex max-w-[26rem] flex-col gap-2">
      <p className="text-sm">
        {shown
          ? `Type the PIN ${props.target.name} shows.`
          : `${props.target.name} wants a PIN before Bosh plays on it. It shows one when asked.`}
      </p>
      {shown ? (
        <div className="flex flex-wrap items-end gap-2">
          <Field
            label="PIN"
            value={pin}
            autoComplete="one-time-code"
            inputMode="numeric"
            spellCheck={false}
            className="w-40 [&_input]:font-mono"
            error={problem || undefined}
            onChange={(event) => setPin(event.target.value)}
          />
          <Button type="submit" kind="secondary" busy={busy === "pairing" && "Pairing…"}>
            Pair and play
          </Button>
          <Button type="button" kind="quiet" onClick={() => void show()} busy={busy === "showing" && "Asking…"}>
            Show a new PIN
          </Button>
        </div>
      ) : (
        <div className="flex flex-wrap gap-2">
          <Button type="button" kind="secondary" onClick={() => void show()} busy={busy === "showing" && "Asking…"}>
            Show a PIN on the TV
          </Button>
          <Button type="button" kind="quiet" onClick={props.onCancel}>
            Not now
          </Button>
        </div>
      )}
      {!shown && problem && (
        <p role="alert" className="text-sm text-danger">
          {problem}
        </p>
      )}
    </form>
  );
}
