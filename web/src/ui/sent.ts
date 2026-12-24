// What a form sent, beside what's typed in it by the time it's answered.
import { useRef } from "react";

/**
 * An answer is about what was sent: a field changed since keeps what was
 * typed, and isn't marked by a refusal of what was there before. `send`
 * notes the fields as they're sent; `changed` says whether one is another
 * by now, spaces around it aside, as they aren't sent.
 */
export function useSent<Fields extends Record<string, string>>(fields: Fields) {
  const now = useRef(fields);
  now.current = fields;
  const sent = useRef(fields);
  return {
    send: () => {
      sent.current = now.current;
    },
    changed: (field: keyof Fields) => now.current[field]!.trim() !== sent.current[field]!.trim(),
  };
}
