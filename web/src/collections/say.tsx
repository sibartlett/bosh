// Words said to screen readers only, politely: a move in a list, a count
// that changed. Said afresh each time, so the same words are read again.
import { useCallback, useState } from "react";

export function useSay() {
  const [text, setText] = useState("");
  const say = useCallback((words: string) => {
    setText("");
    requestAnimationFrame(() => setText(words));
  }, []);
  const live = (
    <p className="sr-only" role="status">
      {text}
    </p>
  );
  return { say, live };
}
