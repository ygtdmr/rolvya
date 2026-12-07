/** One tone scale for status chips, list icons and chart marks (ADR 0051). */
export type Tone = "critical" | "risk" | "below" | "primary" | "ok" | "neutral";
export const TONES: readonly Tone[] = [
  "critical",
  "risk",
  "below",
  "primary",
  "ok",
  "neutral",
];
/** Static class names so Tailwind sees every utility at build time. */
export const toneText: Record<Tone, string> = {
  critical: "text-tone-critical-text",
  risk: "text-tone-risk-text",
  below: "text-tone-below-text",
  primary: "text-tone-primary-text",
  ok: "text-tone-ok-text",
  neutral: "text-tone-neutral-text",
};
export const toneFill: Record<Tone, string> = {
  critical: "bg-tone-critical",
  risk: "bg-tone-risk",
  below: "bg-tone-below",
  primary: "bg-tone-primary",
  ok: "bg-tone-ok",
  neutral: "bg-tone-neutral",
};
export const toneSoft: Record<Tone, string> = {
  critical: "bg-tone-critical-soft text-tone-critical-text",
  risk: "bg-tone-risk-soft text-tone-risk-text",
  below: "bg-tone-below-soft text-tone-below-text",
  primary: "bg-tone-primary-soft text-tone-primary-text",
  ok: "bg-tone-ok-soft text-tone-ok-text",
  neutral: "bg-tone-neutral-soft text-tone-neutral-text",
};
/** CSS variable of a tone's mark colour, for SVG fills and strokes. */
export const toneVar = (tone: Tone) => `var(--color-tone-${tone})`;
