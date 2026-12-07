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

export type WaterfallStep = {
  key: string;
  label: string;
  value: number;
  kind: "start" | "delta" | "end";
};

interface Placed {
  step: WaterfallStep;
  from: number;
  to: number;
  shown: number;
  tone: Tone;
  solid: boolean;
}

/** Running totals: a start sets the total, deltas move it, an end shows it. */
export function placeSteps(steps: WaterfallStep[]): Placed[] {
  let total = 0;
  return steps.map((step) => {
    if (step.kind === "start") {
      total = step.value;
      return {
        step,
        from: 0,
        to: total,
        shown: total,
        tone: "primary",
        solid: true,
      };
    }
    if (step.kind === "end")
      return {
        step,
        from: 0,
        to: total,
        shown: total,
        tone: "ok",
        solid: true,
      };
    const from = total;
    total += step.value;
    return {
      step,
      from,
      to: total,
      shown: step.value,
      tone: step.value < 0 ? "risk" : "ok",
      solid: false,
    };
  });
}

const M = { top: 12, right: 8, bottom: 28, left: 56 };

/** Budget waterfall: ceiling, reserved and committed steps, headroom. */
export function Waterfall({
  steps,
  format,
  label,
  height = 220,
}: {
  steps: WaterfallStep[];
  format: (n: number) => string;
  label: string;
  height?: number;
}) {
  const t = useT();
  const [ref, width] = useWidth<HTMLElement>();
  const [tip, setTip] = useState<TipState | null>(null);
  const placed = placeSteps(steps);
  const innerW = Math.max(width - M.left - M.right, 1);
  const innerH = height - M.top - M.bottom;
  const x = scaleBand({
    domain: steps.map((s) => s.key),
    range: [0, innerW],
    padding: 0.28,
  });
  const values = placed.flatMap((p) => [p.from, p.to]);
  const y = scaleLinear({
    domain: [Math.min(0, ...values), Math.max(1, ...values)],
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
          {placed.map((p, i) => {
            const bx = x(p.step.key) ?? 0;
            const top = y(Math.max(p.from, p.to));
            const bottom = y(Math.min(p.from, p.to));
            const next = placed[i + 1];
            return (
              <g key={p.step.key}>
                <rect
                  className="motion-grow-y"
                  style={{ "--i": i } as CSSProperties}
                  data-step={p.step.key}
                  data-value={p.step.kind === "delta" ? p.to : p.shown}
                  x={bx}
                  y={top}
                  width={x.bandwidth()}
                  height={Math.max(bottom - top, 1)}
                  rx={6}
                  fill={markFill(p.tone, p.solid)}
                  onPointerEnter={() =>
                    setTip({
                      left: M.left + bx + x.bandwidth() / 2,
                      top: M.top + top,
                      parts: [p.step.label, format(p.shown)],
                    })
                  }
                  onPointerLeave={() => setTip(null)}
                />
                {next && (
                  <line
                    x1={bx + x.bandwidth()}
                    x2={x(next.step.key) ?? 0}
                    y1={y(p.to)}
                    y2={y(p.to)}
                    className="stroke-line-strong"
                    strokeDasharray="2 3"
                  />
                )}
                <text
                  x={bx + x.bandwidth() / 2}
                  y={innerH + 18}
                  textAnchor="middle"
                  className="fill-muted text-[11px]"
                >
                  {p.step.label}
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
        rows={placed.map((p) => [p.step.label, format(p.shown)])}
      />
    </figure>
  );
}
