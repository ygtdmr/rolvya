import { useEffect, useRef, useState } from "react";
import { PatternLines } from "@visx/pattern";
import { Tooltip } from "@visx/tooltip";
import { TONES, toneVar, type Tone } from "../ui/tone";

/** One diagonal stripe pattern per tone, ids `hatch-<tone>`. */
export function HatchPatterns() {
  return (
    <g aria-hidden>
      {TONES.map((tone) => (
        <PatternLines
          key={tone}
          id={`hatch-${tone}`}
          width={6}
          height={6}
          stroke={toneVar(tone)}
          strokeWidth={1.5}
          background={`var(--color-tone-${tone}-soft)`}
          orientation={["diagonal"]}
        />
      ))}
    </g>
  );
}

/** Fill for a mark: solid for the highlighted one, hatched otherwise. */
export const markFill = (tone: Tone, solid: boolean) =>
  solid ? toneVar(tone) : `url(#hatch-${tone})`;

/** Width of a chart's container, kept current by a ResizeObserver. */
export function useWidth<T extends Element>(fallback = 640) {
  const ref = useRef<T>(null);
  const [width, setWidth] = useState(fallback);
  useEffect(() => {
    const el = ref.current;
    if (!el) return;
    const observer = new ResizeObserver(([entry]) => {
      const next = entry?.contentRect.width ?? 0;
      if (next > 0) setWidth(Math.round(next));
    });
    observer.observe(el);
    return () => observer.disconnect();
  }, []);
  return [ref, width] as const;
}

export interface TipState {
  left: number;
  top: number;
  parts: string[];
}

/** The reference pill tooltip: identifier | value | label. */
export function ChartTip({ tip }: { tip: TipState | null }) {
  if (!tip) return null;
  return (
    <Tooltip
      unstyled
      applyPositionStyle
      left={tip.left}
      top={tip.top}
      offsetLeft={0}
      offsetTop={-40}
      className="pointer-events-none z-10 -translate-x-1/2 rounded-pill bg-active px-3 py-1.5 text-xs whitespace-nowrap text-active-ink shadow-raised"
    >
      {tip.parts.map((p, i) => (
        <span key={i} className="tabular">
          {i > 0 && <span className="mx-1.5 opacity-50">|</span>}
          {p}
        </span>
      ))}
    </Tooltip>
  );
}
