import { useSyncExternalStore } from "react";

/** True while the media query matches; follows changes live. */
export function useMedia(query: string): boolean {
  return useSyncExternalStore(
    (onChange) => {
      const list = window.matchMedia(query);
      list.addEventListener("change", onChange);
      return () => list.removeEventListener("change", onChange);
    },
    () => window.matchMedia(query).matches,
    () => false,
  );
}

/** The mobile layout (sidebar in a sheet) applies below 768px. */
export const MOBILE = "(max-width: 767px)";
