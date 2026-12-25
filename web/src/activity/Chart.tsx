// A chart card (DESIGN.md#sparklines-and-charts): its title, a line on
// what matters, a legend, and one small SVG plot of columns (stacked), an
// area, a line, or an area under a line, on one y axis; a value under the
// pointer or the arrow keys, and Show as a table. No charting library:
// the plot is drawn at its own width, so its text stays at the type
// scale whatever the card's size, and again when that changes.
import { useEffect, useId, useRef, useState, type KeyboardEvent, type PointerEvent, type ReactNode } from "react";
import { useTranslation } from "react-i18next";
import { cx } from "../ui";

/** How a series is keyed in the legend and the tip: a swatch of its step, or the line. */
export type SeriesKey = "k-1" | "k-2" | "k-3" | "k-host" | "line";

export type Series = {
  name: string;
  /** A value per hour or day; none where nothing was measured. */
  values: (number | null)[];
  key: SeriesKey;
};

export type ChartProps = {
  id: string;
  title: string;
  /** What matters, said in a line ("Busiest at 9 PM: 8 at once"); a "nothing yet" line when empty. */
  summary: ReactNode;
  wide?: boolean;
  /** The x axis's labels, and the tip's and the table's (the last hour as "This hour"). */
  labels: string[];
  heads: string[];
  by: "hour" | "day";
  /** Columns, stacked in order from the baseline. */
  stacks?: Series[];
  /** An area, under the line if there's one. */
  area?: Series;
  line?: Series;
  /** At least this on the y axis (a limit, 100%). */
  max: number;
  limit?: { value: number; label: string };
  /** A value as the axis, the tip and the table write it. */
  format: (value: number) => string;
  /** The axis's own, where its steps keep one unit and the values don't. */
  tick?: (value: number) => string;
  /** The plot's name for screen readers. */
  spoken: string;
  legend?: boolean;
};

const height = { wide: 240, narrow: 190 };
const pad = { left: 40, right: 4, top: 10, bottom: 24 };

/** The plot's width, as its box is now. */
function useWidth(): [React.RefObject<HTMLDivElement | null>, number] {
  const box = useRef<HTMLDivElement>(null);
  const [width, setWidth] = useState(600);
  useEffect(() => {
    const element = box.current;
    if (!element) return;
    const measure = () => {
      if (element.clientWidth > 0) setWidth(element.clientWidth);
    };
    measure();
    if (typeof ResizeObserver === "undefined") return;
    const watcher = new ResizeObserver(measure);
    watcher.observe(element);
    return () => watcher.disconnect();
  }, []);
  return [box, width];
}

/** Round steps for the y axis, from 0 to at least `max`, about four of them. */
export function niceTicks(max: number): number[] {
  const raw = Math.max(1, max) / 4;
  const magnitude = 10 ** Math.floor(Math.log10(raw));
  const step = [1, 2, 5, 10].map((m) => m * magnitude).find((s) => s >= raw) ?? raw;
  return Array.from({ length: Math.ceil(max / step - 1e-9) + 1 }, (_, i) => +(i * step).toFixed(6));
}

/* eslint-disable bosh/no-literal-words -- SVG path commands, never read */

/** A column's top, rounded (4px, DESIGN.md's data end), anchored square to the baseline. */
function roundTop(x: number, y: number, w: number, h: number): string {
  const r = Math.min(4, h, w / 2);
  const f = (n: number) => n.toFixed(1);
  return `M${f(x)} ${f(y + h)}V${f(y + r)}Q${f(x)} ${f(y)} ${f(x + r)} ${f(y)}H${f(x + w - r)}Q${f(x + w)} ${f(y)} ${f(x + w)} ${f(y + r)}V${f(y + h)}Z`;
}

type Point = { x: number; y: number };

/** A line through points. */
function linePath(points: Point[]): string {
  return points.map((p, k) => `${k ? "L" : "M"}${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join(" ");
}

/** An area from the baseline up to points and down again. */
function areaPath(points: Point[], base: number): string {
  const first = points[0];
  const last = points[points.length - 1];
  if (!first || !last) return "";
  return `M${first.x.toFixed(1)} ${base.toFixed(1)} ${points.map((p) => `L${p.x.toFixed(1)} ${p.y.toFixed(1)}`).join(" ")} L${last.x.toFixed(1)} ${base.toFixed(1)}Z`;
}

/* eslint-enable bosh/no-literal-words */

/** A path through the values measured, broken where one is missing. */
function runs(values: (number | null)[]): { i: number; v: number }[][] {
  const out: { i: number; v: number }[][] = [];
  let run: { i: number; v: number }[] = [];
  values.forEach((v, i) => {
    if (v == null) {
      if (run.length) out.push(run);
      run = [];
    } else run.push({ i, v });
  });
  if (run.length) out.push(run);
  return out;
}

export function ChartCard(props: ChartProps) {
  const { t } = useTranslation("activity");
  const titleId = useId();
  const [box, width] = useWidth();
  const [at, setAt] = useState<number | null>(null);
  const [spokenAt, setSpokenAt] = useState("");
  const n = props.labels.length;
  const w = Math.max(240, width);
  const h = w > 700 ? height.wide : height.narrow;
  const iw = w - pad.left - pad.right;
  const ih = h - pad.top - pad.bottom;
  const step = n ? iw / n : iw;
  const columnWidth = Math.min(24, step * 0.62);
  const ticks = niceTicks(props.max);
  const top = ticks[ticks.length - 1] ?? 1;
  const y = (v: number) => pad.top + ih - (Math.min(v, top) / top) * ih;
  const cx_ = (i: number) => pad.left + i * step + step / 2;

  const columns: ReactNode[] = [];
  if (props.stacks) {
    for (let i = 0; i < n; i++) {
      let sum = 0;
      const x = pad.left + i * step + (step - columnWidth) / 2;
      const shown = props.stacks.filter((s) => (s.values[i] ?? 0) > 0);
      shown.forEach((s, j) => {
        const v = s.values[i] ?? 0;
        const y1 = y(sum + v);
        const y0 = y(sum);
        // A 2px gap of the card's surface between segments.
        const tall = Math.max(0, y0 - y1 - (j ? 2 : 0));
        const cls = s.key.replace("k-", "c");
        columns.push(
          j === shown.length - 1 ? (
            <path key={`${i}-${j}`} className={cls} d={roundTop(x, y1, columnWidth, tall)} />
          ) : (
            <rect
              key={`${i}-${j}`}
              className={cls}
              x={x.toFixed(1)}
              y={y1.toFixed(1)}
              width={columnWidth.toFixed(1)}
              height={tall.toFixed(1)}
            />
          ),
        );
        sum += v;
      });
    }
  }
  const points = (run: { i: number; v: number }[]) => run.map((p) => ({ x: cx_(p.i), y: y(p.v) }));
  const areaPaths = props.area ? runs(props.area.values).map((run) => areaPath(points(run), y(0))) : [];
  const linePaths = props.line ? runs(props.line.values).map((run) => linePath(points(run))) : [];
  // A lone point has no line to draw: a dot shows it.
  const lineDots = props.line
    ? runs(props.line.values)
        .filter((run) => run.length === 1)
        .flatMap((run) => run)
    : [];

  const every = n <= 8 ? 1 : n <= 24 ? (w > 520 ? 3 : 6) : w > 520 ? 5 : 7;
  const xTicks = props.labels.map((label, i) => {
    const last = i === n - 1;
    const shown = (i % every === 0 && n - 1 - i >= every / 2) || last;
    return shown ? (
      <text key={i} className="tick" x={cx_(i).toFixed(1)} y={h - 6} textAnchor={last ? "end" : "middle"}>
        {label}
      </text>
    ) : null;
  });

  const all = [...(props.stacks ?? []), ...(props.area ? [props.area] : []), ...(props.line ? [props.line] : [])];
  const tipRows = (i: number) => {
    const rows = all.map((s) => ({ name: s.name, key: s.key, value: s.values[i] }));
    // No total where no stack has a value: not 0, which would read as nothing.
    const known = props.stacks && props.stacks.length > 1 && props.stacks.some((s) => s.values[i] != null);
    const total = known ? (props.stacks ?? []).reduce((sum, s) => sum + (s.values[i] ?? 0), 0) : null;
    return { rows, total };
  };
  const tipText = (i: number) => {
    const { rows, total } = tipRows(i);
    return [
      props.heads[i],
      ...rows.map((r) => `${r.name}: ${r.value == null ? "–" : props.format(r.value)}`),
      ...(total == null ? [] : [`${t("dashboard.total")}: ${props.format(total)}`]),
    ].join(", ");
  };

  const index = (event: PointerEvent<SVGRectElement>) => {
    const rect = event.currentTarget.ownerSVGElement?.getBoundingClientRect();
    if (!rect || rect.width === 0) return null;
    const x = ((event.clientX - rect.left) / rect.width) * w;
    return Math.max(0, Math.min(n - 1, Math.floor((x - pad.left) / step)));
  };
  const keys = (event: KeyboardEvent<HTMLDivElement>) => {
    if (!n) return;
    const now = at ?? n - 1;
    const next =
      event.key === "ArrowLeft"
        ? now - 1
        : event.key === "ArrowRight"
          ? now + 1
          : event.key === "Home"
            ? 0
            : event.key === "End"
              ? n - 1
              : null;
    if (next == null) return;
    event.preventDefault();
    const i = Math.max(0, Math.min(n - 1, next));
    setAt(i);
    setSpokenAt(tipText(i));
  };

  const tip = at == null ? null : tipRows(at);
  const tipLeft = at == null ? 0 : Math.min(w - 80, Math.max(80, cx_(at)));

  return (
    <section className={cx("chart", props.wide && "wide")} aria-labelledby={titleId}>
      <h2 id={titleId}>{props.title}</h2>
      <p className="chart-line">{props.summary}</p>
      {props.legend !== false && all.length > 1 && (
        <ul className="legend">
          {all.map((s) => (
            <li key={s.name} className={cx("key", s.key !== "line" && s.key)}>
              {s.name}
            </li>
          ))}
        </ul>
      )}
      <div
        ref={box}
        className="plot"
        tabIndex={0}
        role="group"
        aria-label={t(`dashboard.readEach_${props.by}`, { label: props.spoken })}
        onKeyDown={keys}
        onFocus={() => {
          if (at == null && n) {
            setAt(n - 1);
            setSpokenAt(tipText(n - 1));
          }
        }}
        onBlur={() => {
          setAt(null);
          setSpokenAt("");
        }}
      >
        <svg viewBox={`0 0 ${w} ${h}`} width={w} height={h} aria-hidden="true">
          {ticks.map((tick) => (
            <g key={tick}>
              <line className="grid" x1={pad.left} x2={w - pad.right} y1={y(tick).toFixed(1)} y2={y(tick).toFixed(1)} />
              <text className="tick" x={pad.left - 6} y={(y(tick) + 3.5).toFixed(1)} textAnchor="end">
                {(props.tick ?? props.format)(tick)}
              </text>
            </g>
          ))}
          {props.limit && (
            <>
              <line
                className="limit"
                x1={pad.left}
                x2={w - pad.right}
                y1={y(props.limit.value)}
                y2={y(props.limit.value)}
              />
              <text className="limit-label" x={w - 6} y={y(props.limit.value) - 5} textAnchor="end">
                {props.limit.label}
              </text>
            </>
          )}
          <g className="marks">
            {at != null && props.stacks && (
              <rect className="col-hover" x={pad.left + at * step} y={pad.top} width={step} height={ih} />
            )}
            {columns}
            {areaPaths.map((d, k) => (
              <path key={`a${k}`} className="a1" d={d} />
            ))}
            {linePaths.map((d, k) => (
              <path key={`l${k}`} className="l3" d={d} />
            ))}
            {lineDots.map((p) => (
              <circle key={`d${p.i}`} className="dot c3" cx={cx_(p.i)} cy={y(p.v)} r={4} />
            ))}
            {at != null && !props.stacks && (
              <>
                <line className="cross" x1={cx_(at)} x2={cx_(at)} y1={pad.top} y2={pad.top + ih} />
                {props.line && props.line.values[at] != null && (
                  <circle className="dot c3" cx={cx_(at)} cy={y(props.line.values[at] ?? 0)} r={4} />
                )}
              </>
            )}
          </g>
          {xTicks}
          <rect
            className="hit"
            x={pad.left}
            y={0}
            width={iw}
            height={h - pad.bottom}
            onPointerMove={(event) => setAt(index(event))}
            onPointerLeave={() => setAt(null)}
          />
        </svg>
        {tip && at != null && (
          <div className="tip" style={{ left: tipLeft }} aria-hidden="true">
            <b>{props.heads[at]}</b>
            {tip.rows.map((row) => (
              <div key={row.name}>
                <span className={cx("key", row.key !== "line" && row.key)}>{row.name}</span>
                <span>{row.value == null ? "–" : props.format(row.value)}</span>
              </div>
            ))}
            {tip.total != null && (
              <div>
                <span>{t("dashboard.total")}</span>
                <span>{props.format(tip.total)}</span>
              </div>
            )}
          </div>
        )}
        <span className="sr-only" aria-live="polite">
          {spokenAt}
        </span>
      </div>
      <details>
        <summary className="tap-room">{t("dashboard.showTable")}</summary>
        <div className="tbl-wrap">
          <table>
            <thead>
              <tr>
                <th scope="col">{t(props.by === "hour" ? "dashboard.hour" : "dashboard.day")}</th>
                {all.map((s) => (
                  <th key={s.name} scope="col">
                    {s.name}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {props.heads.map((head, i) => (
                <tr key={i}>
                  <th scope="row">{head}</th>
                  {all.map((s) => (
                    <td key={s.name}>{s.values[i] == null ? "–" : props.format(s.values[i] ?? 0)}</td>
                  ))}
                </tr>
              ))}
            </tbody>
          </table>
        </div>
      </details>
    </section>
  );
}
