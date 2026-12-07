/** Content placeholder while the first snapshot loads. */
export function Skeleton({ label }: { label: string }) {
  return (
    <div role="status" aria-label={label} className="grid gap-3">
      {[0, 1, 2].map((i) => (
        <span key={i} className="motion-shimmer h-24 rounded-card bg-ink/5" />
      ))}
    </div>
  );
}
