import { ChevronRight, Sparkles } from "lucide-react";
import { AppLink } from "./link";

/** The one gradient card per page; only for a real item that waits. */
export function HighlightCard({
  chip,
  counter,
  value,
  title,
  body,
  action,
}: {
  chip: string;
  counter?: string;
  value: string;
  title: string;
  body: string;
  action: { label: string; to: string };
}) {
  return (
    <section className="surface-mesh motion-rise relative isolate flex min-h-80 flex-col overflow-hidden rounded-card p-6 text-white shadow-raised">
      <span
        aria-hidden
        className="motion-drift pointer-events-none absolute -top-24 -right-20 -z-10 size-72 rounded-full bg-[radial-gradient(circle,rgb(255_255_255/0.28)_0%,transparent_65%)] blur-2xl"
      />
      <span
        aria-hidden
        className="motion-drift pointer-events-none absolute -bottom-28 -left-16 -z-10 size-80 rounded-full bg-[radial-gradient(circle,var(--color-glow-4)_0%,transparent_60%)] opacity-40 blur-3xl [--drift-x:-14px] [--drift-y:12px]"
      />
      <span
        aria-hidden
        className="pointer-events-none absolute -right-12 -bottom-16 -z-10 size-64 rounded-full border border-white/20"
      />
      <span
        aria-hidden
        className="pointer-events-none absolute -right-2 -bottom-6 -z-10 size-40 rounded-full border border-white/15"
      />
      <div className="flex items-center justify-between gap-3 text-xs">
        <span className="inline-flex items-center gap-1.5 rounded-pill border border-white/30 bg-white/10 px-2.5 py-1 backdrop-blur-sm">
          <Sparkles aria-hidden className="size-3.5" />
          {chip}
        </span>
        {counter && <span className="text-white/80">{counter}</span>}
      </div>
      <p className="mt-6 text-5xl font-light tracking-tight tabular">{value}</p>
      <h2 className="mt-4 text-2xl leading-tight font-medium">{title}</h2>
      <p className="mt-3 text-sm text-white/80">{body}</p>
      <AppLink
        to={action.to}
        className="mt-auto inline-flex w-fit items-center gap-1.5 rounded-pill bg-white px-4 py-2 text-sm font-medium text-[#141414] shadow-raised"
      >
        {action.label}
        <ChevronRight aria-hidden className="size-4" />
      </AppLink>
    </section>
  );
}
