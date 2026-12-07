import type { CSSProperties } from "react";
import { useState } from "react";
import { scaleBand, scaleLinear } from "@visx/scale";
import { useT } from "../../i18n/locale";
import type { Tone } from "../ui/tone";
import { ChartTable } from "./chart-table";
import {
  ChartTip,
  HatchPatterns,
  markFill,
  useWidth,
  type TipState,
} from "./patterns";

export interface BarDatum {
  key: string;
  label: string;
  value: number;
  tone: Tone;
}

const M = { top: 12, right: 8, bottom: 28, left: 56 };

/** Hatched columns; the last one solid when it is the current period. */
export function HatchedBars({
  data,
  highlightLast,
  format,
  label,
  height = 220,
}: {
  data: BarDatum[];
  highlightLast?: boolean;
  format: (n: number) => string;
  label: string;
  height?: number;
}) {
  const t = useT();
  const [ref, width] = useWidth<HTMLElement>();
  const [tip, setTip] = useState<TipState | null>(null);
  const innerW = Math.max(width - M.left - M.right, 1);
  const innerH = height - M.top - M.bottom;
  const x = scaleBand({
    domain: data.map((d) => d.key),
    range: [0, innerW],
    padding: 0.28,
  });
  const max = Math.max(0, ...data.map((d) => d.value));
  const y = scaleLinear({
    domain: [0, max || 1],
    range: [innerH, 0],
    nice: true,
  });
  return (
    <figure ref={ref} className="relative m-0">
      <svg width={width} height={height} aria-hidden className="block">
        <HatchPatterns />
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
          {data.map((d, i) => {
            const solid = Boolean(highlightLast) && i === data.length - 1;
            const bx = x(d.key) ?? 0;
            const by = y(Math.max(d.value, 0));
            return (
              <g key={d.key}>
                <rect
                  className="motion-grow-y"
                  style={{ "--i": i } as CSSProperties}
                  data-bar={d.key}
                  x={bx}
                  y={by}
                  width={x.bandwidth()}
                  height={Math.max(innerH - by, 0)}
                  rx={6}
                  fill={markFill(d.tone, solid)}
                  onPointerEnter={() =>
                    setTip({
                      left: M.left + bx + x.bandwidth() / 2,
                      top: M.top + by,
                      parts: [d.label, format(d.value)],
                    })
                  }
                  onPointerLeave={() => setTip(null)}
                />
                <text
                  x={bx + x.bandwidth() / 2}
                  y={innerH + 18}
                  textAnchor="middle"
                  className="fill-muted text-[11px]"
                >
                  {d.label}
                </text>
              </g>
            );
          })}
        </g>
      </svg>
      <ChartTip tip={tip} />
      <ChartTable
        caption={label}
        columns={[t("chart.item"), t("chart.value")]}
        rows={data.map((d) => [d.label, format(d.value)])}
      />
    </figure>
  );
}
