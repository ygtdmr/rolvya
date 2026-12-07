import { createContext, useContext } from "react";
import type { Section, Snapshot } from "../api/model";
import type { useProjectData } from "./useProjectData";

export type ProjectData = ReturnType<typeof useProjectData>;

export interface PanelValue {
  data: ProjectData;
  /** The project in scope: the route's project, or the last one used. */
  project: string | null;
  /** Opens a section of the current project, optionally with a task. */
  go: (section: Section, task?: string | null) => void;
  /** Changes the selected task of the current page without a new entry. */
  selectTask: (task: string | null) => void;
}

const PanelContext = createContext<PanelValue | null>(null);
export const PanelProvider = PanelContext.Provider;

export function usePanel(): PanelValue {
  const value = useContext(PanelContext);
  if (!value) throw Error("usePanel outside the panel shell");
  return value;
}

/** The loaded snapshot; section routes render only once it exists. */
export function useSnapshot(): Snapshot {
  const snapshot = usePanel().data.snapshot;
  if (!snapshot) throw Error("section rendered without a snapshot");
  return snapshot;
}
