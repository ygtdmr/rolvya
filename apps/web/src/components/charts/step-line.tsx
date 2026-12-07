import { useState } from "react";
import { scaleLinear, scaleTime } from "@visx/scale";
import { useFormat, useT } from "../../i18n/locale";
import { ChartTable } from "./chart-table";
import { ChartTip, useWidth, type TipState } from "./patterns";

export interface StepPoint {
  x: Date;
  y: number;
}

/** SVG path that holds each value until the next point (step-after). */
export function stepPath(points: { x: number; y: number }[]): string {
  return points
    .map((p, i) => (i === 0 ? `M${p.x},${p.y}` : `H${p.x}V${p.y}`))
    .join("");
}

const M = { top: 16, right: 12, bottom: 28, left: 56 };

/** A value over time that changes in steps, with optional event markers. */
export function StepLine({
  points,
  annotations = [],
  format,
  label,
  emptyLabel,
  height = 200,
}: {
  points: StepPoint[];
  annotations?: { x: Date; text: string }[];
  format: (n: number) => string;
  label: string;
  emptyLabel: string;
  height?: number;
}) {
  const t = useT();
  const f = useFormat();
  const [ref, width] = useWidth<HTMLElement>();
  const [tip, setTip] = useState<TipState | null>(null);
  if (points.length < 2)
    return <p className="py-8 text-center text-sm text-muted">{emptyLabel}</p>;
  const sorted = [...points].sort((a, b) => +a.x - +b.x);
  const innerW = Math.max(width - M.left - M.right, 1);
  const innerH = height - M.top - M.bottom;
  const x = scaleTime({
    domain: [sorted[0]!.x, sorted.at(-1)!.x],
    range: [0, innerW],
  });
  const max = Math.max(0, ...sorted.map((p) => p.y));
  const y = scaleLinear({
    domain: [0, max || 1],
    range: [innerH, 0],
    nice: true,
  });
  const xy = sorted.map((p) => ({ x: x(p.x), y: y(p.y) }));
  return (
    <figure ref={ref} className="relative m-0">
      <svg width={width} height={height} aria-hidden className="block">
        <g transform={`translate(${M.left},${M.top})`}>
          {y.ticks(4).map((v) => (
            <g key={v} transform={`translate(0,${y(v)})`}>
              <line x2={innerW} className="stroke-line" strokeDasharray="2 4" />
              <text
                x={-8}
                dy="0.32em"
                textAnchor="end"
                className="fill-muted text-[11px] tabular"
              >
                {format(v)}
              </text>
            </g>
          ))}
          {annotations.map((a, i) => (
            <g key={i} transform={`translate(${x(a.x)},0)`}>
              <line
                y2={innerH}
                className="stroke-tone-neutral"
                strokeDasharray="3 3"
              />
              <text
                y={-4}
                textAnchor="middle"
                className="fill-muted text-[11px]"
              >
                {a.text}
              </text>
            </g>
          ))}
          <path
            d={stepPath(xy)}
            fill="none"
            pathLength={1}
            className="motion-draw stroke-tone-primary"
            strokeWidth={2}
          />
          {xy.map((p, i) => (
            <circle
              key={i}
              cx={p.x}
              cy={p.y}
              r={4}
              className="fill-card stroke-tone-primary"
              strokeWidth={2}
              onPointerEnter={() =>
                setTip({
                  left: M.left + p.x,
                  top: M.top + p.y,
                  parts: [f.date(+sorted[i]!.x), format(sorted[i]!.y)],
                })
              }
              onPointerLeave={() => setTip(null)}
            />
          ))}
        </g>
      </svg>
      <ChartTip tip={tip} />
      <ChartTable
        caption={label}
        columns={[t("chart.date"), t("chart.value")]}
        rows={sorted.map((p) => [f.date(+p.x), format(p.y)])}
      />
    </figure>
  );
}
