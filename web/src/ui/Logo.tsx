// The logo (DESIGN.md#icons-and-the-brand): the ticket mark and the italic
// "bosh" wordmark, drawn in the page rather than as a picture, so its
// colors are the tokens' and follow Appearance as the page does, pinned or
// not. A picture's own dark rule follows only the system's setting, which
// some browsers (Safari) keep to even with Appearance pinned against it.
import { cx } from "./cx";

/** The logo; with `label`, named as an image, else beside a name of its own. */
export function Logo({ label, className }: { label?: string; className?: string }) {
  return (
    <svg
      xmlns="http://www.w3.org/2000/svg"
      viewBox="0 0 291 68"
      width={291}
      height={68}
      className={cx("brand-logo", className)}
      {...(label ? { role: "img", "aria-label": label } : { "aria-hidden": true, focusable: false })}
    >
      <g className="fill-brand" transform="translate(-4 2) scale(1.2)">
        <path
          fillRule="evenodd"
          d="M8 16h48v10a6 6 0 0 0 0 12v10H8V38a6 6 0 0 0 0-12z M32 20c-1 7-4 10-11 12 7 1 10 5 11 12 2-7 5-11 11-12-6-2-9-5-11-12z"
          transform="rotate(-9 32 32)"
        />
      </g>
      <g className="fill-ink" transform="translate(82)">
        <g transform="translate(14 2) skewX(-12)" fillRule="evenodd">
          <path d="M0 3 18 0v24c4-5 9-7 15-7 11 0 17 8 17 20 0 16-10 27-26 27-10 0-20-3-24-7zm18 40v12c1 2 3 3 6 3 6 0 9-9 9-20 0-8-2-12-6-12-5 0-9 8-9 17z" />
          <path d="M79 17c14 0 22 8 22 21 0 16-11 26-27 26-14 0-22-8-22-21 0-15 11-26 27-26zm0 6c-7 0-10 14-10 25 0 6 2 10 6 10 7 0 10-16 10-25 0-7-2-10-6-10z" />
          <path d="M142 20l-3 12h-4c-1-6-4-9-9-9-4 0-6 2-6 5 0 7 21 7 21 21 0 10-10 15-23 15-7 0-13-1-18-4l4-13h4c1 7 5 11 11 11 4 0 7-2 7-5 0-7-22-8-22-22 0-9 10-14 22-14 6 0 12 1 16 3z" />
          <path d="M147 3l18-3v26c5-6 10-9 17-9 9 0 14 5 14 15v19c0 4 2 6 6 5l-1 5c-3 2-7 3-11 3-8 0-12-4-12-12V34c0-5-1-7-4-7-5 0-9 8-9 16v20h-18z" />
        </g>
      </g>
    </svg>
  );
}
