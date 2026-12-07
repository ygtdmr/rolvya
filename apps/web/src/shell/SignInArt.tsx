import { useId, type CSSProperties, type ReactNode } from "react";
import { BadgeCheck, Gauge, Workflow } from "lucide-react";
import { useT } from "../i18n/locale";
import { reducedMotion } from "../platform/motion";

/** Agent cards around the orchestrator: position, size and live state. */
const AGENTS = [
  { x: 36, y: 64, state: "ok" },
  { x: 404, y: 48, state: "run" },
  { x: 8, y: 236, state: "run" },
  { x: 436, y: 224, state: "ok" },
  { x: 60, y: 404, state: "wait" },
  { x: 392, y: 412, state: "ok" },
] as const;
const W = 112;
const H = 52;
const HUB = { x: 280, y: 256 };
const DOT = { ok: "#7ee2a0", run: "#9cc8ff", wait: "#ffffff" } as const;

/** A soft curve from the hub to the nearest edge of an agent card. */
function edge(a: (typeof AGENTS)[number]) {
  const cx = a.x + W / 2;
  const cy = a.y + H / 2;
  const tx = cx < HUB.x ? a.x + W : a.x;
  const mx = (HUB.x + tx) / 2;
  return `M${HUB.x} ${HUB.y} C${mx} ${HUB.y} ${mx} ${cy} ${tx} ${cy}`;
}

/**
 * The sign-in illustration: an original, hand-written SVG of an orchestrator
 * dispatching work to agents on remote workers. Decorative only; the three
 * floating cards carry translated text. No logo is drawn here.
 */
export function SignInArt() {
  const t = useT();
  const id = useId().replace(/:/g, "");
  const still = reducedMotion();
  return (
    <aside className="surface-mesh relative isolate m-3 hidden overflow-hidden rounded-app p-10 text-white lg:flex lg:flex-col xl:p-14">
      <div className="motion-rise max-w-md">
        <h2 className="text-4xl leading-[1.08] font-light tracking-tight xl:text-5xl">
          {t("signin.art.title")}
        </h2>
        <p className="mt-4 text-base text-white/75">{t("signin.art.body")}</p>
      </div>
      <div className="relative mx-auto mt-6 w-full max-w-[34rem] flex-1">
        <svg
          viewBox="0 0 560 520"
          aria-hidden
          className="absolute inset-0 h-full w-full"
          preserveAspectRatio="xMidYMid meet"
        >
          <defs>
            <pattern
              id={`${id}-dots`}
              width="22"
              height="22"
              patternUnits="userSpaceOnUse"
            >
              <circle cx="1.5" cy="1.5" r="1.1" fill="#ffffff" opacity="0.14" />
            </pattern>
            <radialGradient id={`${id}-hub`} cx="50%" cy="40%" r="65%">
              <stop offset="0%" stopColor="#ffffff" stopOpacity="0.95" />
              <stop offset="100%" stopColor="#9cc8ff" stopOpacity="0.55" />
            </radialGradient>
            <linearGradient id={`${id}-card`} x1="0" y1="0" x2="0" y2="1">
              <stop offset="0%" stopColor="#ffffff" stopOpacity="0.2" />
              <stop offset="100%" stopColor="#ffffff" stopOpacity="0.07" />
            </linearGradient>
            <radialGradient id={`${id}-fade`} cx="50%" cy="50%" r="55%">
              <stop offset="55%" stopColor="#fff" stopOpacity="1" />
              <stop offset="100%" stopColor="#fff" stopOpacity="0" />
            </radialGradient>
            <mask id={`${id}-mask`}>
              <rect width="560" height="520" fill={`url(#${id}-fade)`} />
            </mask>
          </defs>
          <rect
            width="560"
            height="520"
            fill={`url(#${id}-dots)`}
            mask={`url(#${id}-mask)`}
          />

          {/* Orbits around the orchestrator */}
          <g className="motion-orbit">
            <circle
              cx={HUB.x}
              cy={HUB.y}
              r="104"
              fill="none"
              stroke="#ffffff"
              strokeOpacity="0.22"
              strokeDasharray="2 8"
            />
            <circle cx={HUB.x + 104} cy={HUB.y} r="4" fill="#9cc8ff" />
            <circle cx={HUB.x - 74} cy={HUB.y - 73} r="3" fill="#ffffff" />
          </g>
          <circle
            cx={HUB.x}
            cy={HUB.y}
            r="160"
            fill="none"
            stroke="#ffffff"
            strokeOpacity="0.1"
          />

          {/* Edges, with work flowing out to the agents */}
          {AGENTS.map((a, i) => (
            <g key={`e${i}`}>
              <path
                id={`${id}-e${i}`}
                d={edge(a)}
                fill="none"
                stroke="#ffffff"
                strokeOpacity="0.22"
                strokeWidth="1.5"
              />
              <path
                d={edge(a)}
                fill="none"
                stroke={DOT[a.state]}
                strokeOpacity="0.9"
                strokeWidth="1.5"
                strokeDasharray="4 14"
                strokeLinecap="round"
                className="motion-flow"
                style={{ "--i": i } as CSSProperties}
              />
              {!still && a.state === "run" && (
                <circle r="3.5" fill="#ffffff">
                  <animateMotion
                    dur={`${2.4 + i * 0.3}s`}
                    repeatCount="indefinite"
                    rotate="auto"
                  >
                    <mpath href={`#${id}-e${i}`} />
                  </animateMotion>
                </circle>
              )}
            </g>
          ))}

          {/* Agent cards */}
          {AGENTS.map((a, i) => (
            <g
              key={`a${i}`}
              className="motion-float"
              style={{ "--i": i } as CSSProperties}
            >
              <rect
                x={a.x}
                y={a.y}
                width={W}
                height={H}
                rx="14"
                fill={`url(#${id}-card)`}
                stroke="#ffffff"
                strokeOpacity="0.3"
              />
              <circle
                cx={a.x + 22}
                cy={a.y + H / 2}
                r="11"
                fill="#ffffff"
                fillOpacity="0.16"
                stroke="#ffffff"
                strokeOpacity="0.4"
              />
              <path
                d={`M${a.x + 17} ${a.y + H / 2 + 1} l3.5 3.5 l6.5 -7`}
                fill="none"
                stroke="#ffffff"
                strokeWidth="1.6"
                strokeLinecap="round"
                strokeLinejoin="round"
                opacity={a.state === "ok" ? 1 : 0}
              />
              <rect
                x={a.x + 42}
                y={a.y + 17}
                width="50"
                height="6"
                rx="3"
                fill="#ffffff"
                fillOpacity="0.55"
              />
              <rect
                x={a.x + 42}
                y={a.y + 29}
                width="34"
                height="5"
                rx="2.5"
                fill="#ffffff"
                fillOpacity="0.25"
              />
              <circle
                cx={a.x + W - 14}
                cy={a.y + 14}
                r="4"
                fill={DOT[a.state]}
                className={a.state === "run" ? "motion-breathe" : undefined}
              />
            </g>
          ))}

          {/* The orchestrator */}
          <circle
            cx={HUB.x}
            cy={HUB.y}
            r="62"
            fill="#ffffff"
            fillOpacity="0.08"
            className="motion-breathe"
          />
          <circle
            cx={HUB.x}
            cy={HUB.y}
            r="44"
            fill={`url(#${id}-hub)`}
            stroke="#ffffff"
            strokeOpacity="0.7"
          />
          <g
            fill="none"
            stroke="#0a1438"
            strokeWidth="2.4"
            strokeLinecap="round"
          >
            <path d={`M${HUB.x - 14} ${HUB.y + 10} L${HUB.x} ${HUB.y - 12}`} />
            <path d={`M${HUB.x} ${HUB.y - 12} L${HUB.x + 14} ${HUB.y + 10}`} />
            <path
              d={`M${HUB.x - 14} ${HUB.y + 10} L${HUB.x + 14} ${HUB.y + 10}`}
            />
          </g>
          <g fill="#0a1438">
            <circle cx={HUB.x} cy={HUB.y - 12} r="4.5" />
            <circle cx={HUB.x - 14} cy={HUB.y + 10} r="4.5" />
            <circle cx={HUB.x + 14} cy={HUB.y + 10} r="4.5" />
          </g>
        </svg>

        <Chip className="top-[6%] left-[30%]" i={0}>
          <BadgeCheck aria-hidden className="size-4 text-[#7ee2a0]" />
          {t("signin.art.verified")}
        </Chip>
        <Chip className="top-[44%] right-[-2%]" i={2}>
          <Workflow aria-hidden className="size-4 text-[#9cc8ff]" />
          {t("signin.art.parallel")}
        </Chip>
        <Chip className="bottom-[4%] left-[26%]" i={4}>
          <Gauge aria-hidden className="size-4" />
          <span>{t("signin.art.budget")}</span>
          <span
            aria-hidden
            className="relative ms-1 h-1.5 w-16 overflow-hidden rounded-full bg-white/20"
          >
            <span className="motion-grow-x absolute inset-y-0 left-0 w-[62%] rounded-full bg-white" />
          </span>
        </Chip>
      </div>
    </aside>
  );
}

function Chip(props: { className: string; i: number; children: ReactNode }) {
  return (
    <p
      className={`motion-float absolute m-0 inline-flex items-center gap-2 rounded-pill border border-white/25 bg-white/12 px-3.5 py-2 text-sm font-medium whitespace-nowrap shadow-[0_8px_30px_rgb(0_0_0/0.18)] backdrop-blur-md ${props.className}`}
      style={{ "--i": props.i } as CSSProperties}
    >
      {props.children}
    </p>
  );
}
