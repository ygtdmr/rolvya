import { tick } from "./engine";
import { seed } from "./seed";
import type { SimState } from "./state";

const KEY = "rolvya.sim.v2";
let state: SimState | null = null;
let version = 0;
let timer: ReturnType<typeof setInterval> | undefined;
let saveTimer: ReturnType<typeof setTimeout> | undefined;
const listeners = new Set<() => void>();

function load(): SimState {
  try {
    const raw = localStorage.getItem(KEY);
    if (raw) {
      const parsed = JSON.parse(raw) as SimState;
      if (parsed.v === 1) return parsed;
    }
  } catch {
    /* A broken saved world is replaced by a fresh one. */
  }
  return seed();
}

/** The live simulated world, created on first use (never at import). */
export function world(): SimState {
  if (!state) {
    state = load();
    // A reload or closed tab inside the save delay must not lose the change.
    if (typeof window !== "undefined") addEventListener("pagehide", flush);
  }
  return state;
}

function flush() {
  if (saveTimer === undefined) return;
  clearTimeout(saveTimer);
  saveTimer = undefined;
  try {
    localStorage.setItem(KEY, JSON.stringify(world()));
  } catch {
    /* Storage full or blocked: the demo keeps running in memory. */
  }
}

function save() {
  clearTimeout(saveTimer);
  saveTimer = setTimeout(flush, 400);
}

function emit() {
  version += 1;
  save();
  listeners.forEach((l) => l());
}

/** Applies a change to the world and notifies the panel. */
export function mutate<T>(change: (s: SimState) => T): T {
  const result = change(world());
  emit();
  return result;
}

function clock() {
  if (timer || typeof window === "undefined") return;
  timer = setInterval(() => {
    const s = world();
    if (!s.signedIn || s.speed === 0) return;
    tick(s, 1000 * s.speed);
    emit();
  }, 1000);
}

export function subscribe(listener: () => void) {
  listeners.add(listener);
  clock();
  return () => {
    listeners.delete(listener);
  };
}
export const getVersion = () => version;

export function setSpeed(speed: SimState["speed"]) {
  mutate((s) => {
    s.speed = speed;
  });
}

/** Starts the world again from the seeded scenario, keeping the sign-in. */
export function reset() {
  const signedIn = world().signedIn;
  state = seed();
  state.signedIn = signedIn;
  state.signedInAt = state.now;
  emit();
}

/** Simulated network latency, so loading and busy states are visible. */
export const latency = (ms = 350) =>
  new Promise<void>((r) => setTimeout(r, ms + Math.random() * ms * 0.6));
