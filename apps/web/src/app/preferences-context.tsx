import { createContext, useContext } from "react";
import { loadPreferences, type Preferences } from "./preferences";

export interface PreferencesValue {
  preferences: Preferences;
  setPreferences: (next: Preferences) => void;
}
const PreferencesContext = createContext<PreferencesValue>({
  preferences: loadPreferences(),
  setPreferences: () => {},
});
/** Display preferences for screens below the router (theme, locale, motion). */
export const PreferencesProvider = PreferencesContext.Provider;
export function usePreferences(): PreferencesValue {
  return useContext(PreferencesContext);
}
