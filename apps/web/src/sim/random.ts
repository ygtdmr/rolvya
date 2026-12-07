/** Small deterministic helpers for the demo simulation. */

/** mulberry32: one step of a seeded generator; returns [value, nextSeed]. */
export function step(seed: number): [number, number] {
  let t = (seed + 0x6d2b79f5) | 0;
  const next = t;
  t = Math.imul(t ^ (t >>> 15), t | 1);
  t ^= t + Math.imul(t ^ (t >>> 7), t | 61);
  return [((t ^ (t >>> 14)) >>> 0) / 4294967296, next];
}

/** A stateful generator over a mutable holder, so the state stays serializable. */
export function rng(holder: { seed: number }) {
  return () => {
    const [value, next] = step(holder.seed);
    holder.seed = next;
    return value;
  };
}

/** FNV-1a over a string, for stable per-goal plans. */
export function hash(text: string): number {
  let h = 0x811c9dc5;
  for (let i = 0; i < text.length; i++) {
    h ^= text.charCodeAt(i);
    h = Math.imul(h, 0x01000193);
  }
  return h >>> 0;
}

/** A lowercase hex string of the given length, derived from a seed. */
export function hex(seed: number, length: number): string {
  let out = "";
  let s = seed | 0;
  while (out.length < length) {
    const [v, next] = step(s);
    s = next;
    out += Math.floor(v * 0x100000000)
      .toString(16)
      .padStart(8, "0");
  }
  return out.slice(0, length);
}

export const iso = (ms: number) =>
  new Date(Math.floor(ms / 1000) * 1000).toISOString().replace(".000Z", "Z");

/** A shallow copy without the given keys. */
export function omit<T extends object, K extends keyof T>(
  value: T,
  keys: readonly K[],
): Omit<T, K> {
  const copy = { ...value };
  for (const k of keys) delete copy[k];
  return copy;
}
