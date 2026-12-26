// The words under a title's download control (specs/web.md#offline-downloads).
import type { ReactNode, Ref } from "react";
import { NamesLine } from "../ui";

/** The control's words, or on a phone (`short`), or only the narrowest (`narrow`), fewer where there are any: its name has them in full. */
export function Label(props: {
  text: string;
  short?: string;
  narrow?: string;
  /** The narrowest's, to know whether they're drawn (useDrawn.ts). */
  drawn?: Ref<HTMLSpanElement>;
  /** The devices the words can name. */
  names?: string[];
  children?: ReactNode;
}) {
  const { text, short, narrow, names = [], children } = props;
  return (
    <span>
      {short ? (
        <>
          <span className="dl-full">
            <NamesLine text={text} names={names} wraps />
          </span>
          <span className="dl-short">{short}</span>
        </>
      ) : narrow ? (
        <>
          <span className="dl-wide">
            <NamesLine text={text} names={names} tail={children} />
          </span>
          <span ref={props.drawn} className="dl-narrow">
            {narrow}
            {children}
          </span>
        </>
      ) : (
        <NamesLine text={text} names={names} tail={children} />
      )}
      {short && children}
    </span>
  );
}
