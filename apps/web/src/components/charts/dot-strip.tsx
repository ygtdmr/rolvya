import type { CSSProperties } from "react";
import { useState } from "react";
import { scaleLinear } from "@visx/scale";
import { useT } from "../../i18n/locale";
import { AppLink } from "../ui/link";
import { toneFill, toneVar, type Tone } from "../ui/tone";
import { cn } from "../../lib/cn";
import { ChartTable } from "./chart-table";
import { ChartTip, useWidth, type TipState } from "./patterns";

export type DotStripPoint = {
  id: string;
  value: number;
  tone: Tone;
  label: string;
  to?: string;
};

const DOT = 10;
const M = { top: 8, right: 12, bottom: 24, left: 12 };

/** Points that share a bin (one dot wide) stack upward. */
export function stackPoints(
  points: DotStripPoint[],
  x: (v: number) => number,
): { point: DotStripPoint; cx: number; level: number }[] {
  const levels = new Map<number, number>();
  return [...points]
    .sort((a, b) => a.value - b.value)
    .map((point) => {
      const bin = Math.floor(x(point.value) / DOT);
      const level = levels.get(bin) ?? 0;
      levels.set(bin, level + 1);
      return { point, cx: bin * DOT + DOT / 2, level };
    });
}

/** Stacked dot strip (like the reference jobs chart), each dot one item. */
export function DotStrip({
  points,
  domain,
  format,
  legend,
  label,
}: {
  points: DotStripPoint[];
  domain: [number, number];
  format: (n: number) => string;
  legend: { tone: Tone; label: string }[];
  label: string;
}) {
  const t = useT();
  const [ref, width] = useWidth<HTMLElement>();
  const [tip, setTip] = useState<TipState | null>(null);
  const innerW = Math.max(width - M.left - M.right, DOT);
  const x = scaleLinear({ domain, range: [0, innerW], clamp: true });
  const placed = stackPoints(points, x);
  const tallest = Math.max(1, ...placed.map((p) => p.level + 1));
  const innerH = Math.max(tallest * DOT, 4 * DOT);
  const height = innerH + M.top + M.bottom;
  const counts = new Map<Tone, number>();
  for (const p of points) counts.set(p.tone, (counts.get(p.tone) ?? 0) + 1);
  return (
    <figure ref={ref} className="relative m-0">
      <ul className="mb-3 flex flex-wrap gap-x-4 gap-y-1 text-sm text-muted">
        {legend.map((l) => (
          <li key={l.tone} className="inline-flex items-center gap-1.5">
            <span
              aria-hidden
              className={cn("size-2 rounded-full", toneFill[l.tone])}
            />
            {l.label}{" "}
            <span className="text-ink tabular">{counts.get(l.tone) ?? 0}</span>
          </li>
        ))}
      </ul>
      <svg
        width={width}
        height={height}
        role="group"
        aria-label={label}
        className="block"
      >
        <g transform={`translate(${M.left},${M.top})`}>
          <line
            y1={innerH + 4}
            y2={innerH + 4}
            x2={innerW}
            className="stroke-line-strong"
          />
          {x.ticks(5).map((v) => (
            <text
              key={v}
              x={x(v)}
              y={innerH + 18}
              textAnchor="middle"
              aria-hidden
              className="fill-muted text-[11px] tabular"
            >
              {format(v)}
            </text>
          ))}
          {placed.map(({ point, cx, level }, i) => {
            const cy = innerH - level * DOT - DOT / 2;
            const show = () =>
              setTip({
                left: M.left + cx,
                top: M.top + cy - DOT / 2,
                parts: [point.id, format(point.value), point.label],
              });
            const dot = (
              <circle
                className="motion-pop"
                style={{ "--i": Math.min(i, 24) } as CSSProperties}
                cx={cx}
                cy={cy}
                r={DOT / 2 - 1}
                fill={toneVar(point.tone)}
                onPointerEnter={show}
                onPointerLeave={() => setTip(null)}
              />
            );
            return point.to ? (
              <AppLink
                key={point.id}
                to={point.to}
                aria-label={`${point.id}, ${point.label}, ${format(point.value)}`}
                onFocus={show}
                onBlur={() => setTip(null)}
                className="focus-visible:outline-none [&:focus-visible>circle]:stroke-focus [&:focus-visible>circle]:stroke-2"
              >
                {dot}
              </AppLink>
            ) : (
              <g key={point.id} aria-hidden>
                {dot}
              </g>
            );
          })}
        </g>
      </svg>
      <ChartTip tip={tip} />
      <ChartTable
        caption={label}
        columns={[t("chart.item"), t("chart.status"), t("chart.value")]}
        rows={points.map((p) => [p.id, p.label, format(p.value)])}
      />
    </figure>
  );
}
