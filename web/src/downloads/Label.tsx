// The words under a title's download control (specs/web.md#offline-downloads).
import type { ReactNode, Ref } from "react";

/** The control's words, or on a phone (`short`), or only the narrowest (`narrow`), fewer where there are any: its name has them in full. */
export function Label(props: {
  text: string;
  short?: string;
  narrow?: string;
  /** The narrowest's, to know whether they're drawn (useDrawn.ts). */
  drawn?: Ref<HTMLSpanElement>;
  children?: ReactNode;
}) {
  const { text, short, narrow, children } = props;
  return (
    <span>
      {short ? (
        <>
          <span className="dl-full">{text}</span>
          <span className="dl-short">{short}</span>
        </>
      ) : narrow ? (
        <>
          <span className="dl-wide">{text}</span>
          <span ref={props.drawn} className="dl-narrow">
            {narrow}
          </span>
        </>
      ) : (
        text
      )}
      {children}
    </span>
  );
}
