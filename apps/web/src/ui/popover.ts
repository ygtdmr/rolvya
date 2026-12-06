import { useEffect, type RefObject } from "react";

/**
 * Shared behaviour for top-bar popovers: focus the chosen entry on open,
 * close on Escape (returning focus to the trigger) or on a press outside.
 */
export function useDismiss(
  open: boolean,
  close: () => void,
  trigger: RefObject<HTMLElement | null>,
  panel: RefObject<HTMLElement | null>,
  focusSelector: string,
) {
  useEffect(() => {
    if (!open) return;
    panel.current?.querySelector<HTMLElement>(focusSelector)?.focus();
    const onKey = (e: KeyboardEvent) => {
      if (e.key !== "Escape") return;
      close();
      trigger.current?.focus();
    };
    const onDown = (e: PointerEvent) => {
      const target = e.target as Node;
      if (
        !panel.current?.contains(target) &&
        !trigger.current?.contains(target)
      )
        close();
    };
    window.addEventListener("keydown", onKey);
    window.addEventListener("pointerdown", onDown);
    return () => {
      window.removeEventListener("keydown", onKey);
      window.removeEventListener("pointerdown", onDown);
    };
  }, [open, close, trigger, panel, focusSelector]);
}
