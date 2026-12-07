import { useEffect, useMemo, useState } from "react";
import { QueryClientProvider } from "@tanstack/react-query";
import { RouterProvider } from "@tanstack/react-router";
import { controllerSource } from "../api/client";
import { simSource } from "../sim/source";
import { registerShell, type ShellUpdate } from "../platform/pwa";
import { direction, htmlLang, LocaleProvider, useT } from "../i18n/locale";
import { loadPreferences, savePreferences } from "./preferences";
import { PreferencesProvider } from "./preferences-context";
import { SessionGate } from "../shell/SignIn";
import { Button } from "../components/ui/button";
import { queryClient } from "../data/query";
import { createAppRouter } from "../router";

const source = __DEMO__ ? simSource : controllerSource;
const router = createAppRouter(source);

export function App() {
  const [prefs, setPrefs] = useState(loadPreferences);
  const [update, setUpdate] = useState<ShellUpdate | null>(null);
  useEffect(() => registerShell(setUpdate), []);
  useEffect(() => {
    savePreferences(prefs);
    const root = document.documentElement;
    const dark = matchMedia("(prefers-color-scheme: dark)");
    const theme = () => {
      const next =
        prefs.theme === "system"
          ? dark.matches
            ? "dark"
            : "light"
          : prefs.theme;
      if (root.dataset.theme === next) return;
      // Colours switch at once: a transition would pass through frames where
      // text and its surface are close in tone (WCAG AA contrast, #99).
      root.dataset.themeSwitch = "";
      root.dataset.theme = next;
      requestAnimationFrame(() =>
        requestAnimationFrame(() => delete root.dataset.themeSwitch),
      );
    };
    theme();
    dark.addEventListener("change", theme);
    root.lang = htmlLang(prefs.locale);
    root.dir = direction(prefs.locale);
    return () => dark.removeEventListener("change", theme);
  }, [prefs]);
  const preferences = useMemo(
    () => ({ preferences: prefs, setPreferences: setPrefs }),
    [prefs],
  );
  const panel = (
    <QueryClientProvider client={queryClient}>
      <PreferencesProvider value={preferences}>
        <RouterProvider router={router} />
      </PreferencesProvider>
    </QueryClientProvider>
  );
  return (
    <LocaleProvider locale={prefs.locale}>
      {update?.available && <UpdateBanner apply={update.apply} />}
      <SessionGate preferences={prefs} setPreferences={setPrefs}>
        {panel}
      </SessionGate>
    </LocaleProvider>
  );
}

function UpdateBanner({ apply }: { apply: () => void }) {
  const t = useT();
  return (
    <div
      role="status"
      className="fixed inset-x-4 bottom-4 z-50 mx-auto flex max-w-md items-center justify-between gap-3 rounded-card border border-line bg-card px-5 py-3 text-sm shadow-raised"
    >
      {t("shell.update")}
      <Button variant="primary" size="sm" onClick={apply}>
        {t("shell.reload")}
      </Button>
    </div>
  );
}
