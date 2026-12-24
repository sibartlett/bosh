// What the limits editor's parts share: a choice among a few, with its line,
// and a part's refusal.
import { cx, Icon } from "../ui";

export function Choice(props: {
  name: string;
  checked: boolean;
  disabled?: boolean;
  label: string;
  line?: string;
  onChange: () => void;
}) {
  return (
    <label
      className={cx(
        "flex min-h-11 items-start gap-3 py-1.5",
        props.disabled ? "cursor-default opacity-60" : "cursor-pointer",
      )}
    >
      <input
        type="radio"
        name={props.name}
        checked={props.checked}
        disabled={props.disabled}
        onChange={props.onChange}
        className="mt-1 size-4 accent-primary"
      />
      <span className="flex flex-col">
        <span className="text-md text-ink">{props.label}</span>
        {props.line && <small className="text-sm text-muted">{props.line}</small>}
      </span>
    </label>
  );
}

/** `id` links it to its control, by `aria-describedby`. */
export function FieldProblem({ error, id }: { error?: string; id?: string }) {
  if (!error) return null;
  return (
    <p id={id} role="alert" className="flex items-center gap-1.5 text-sm text-danger">
      <Icon name="alert" className="size-4" />
      {error}
    </p>
  );
}
