/** Reducer-backed ProjectContext supporting functional `update(fn)` updates and dirty tracking. */

import { createContext, type ReactNode, useCallback, useContext, useMemo, useReducer } from "react";
import type { QuarkProject } from "../api/types";
import { DEFAULT_PROJECT } from "../domain/project";

import { openDocument, projectReducer } from "../domain/projectHistory";

export interface ProjectContextValue {
  project: QuarkProject;
  dirty: boolean;
  setProject: (next: QuarkProject, label?: string) => void;
  undoLabel: string | undefined;
  undo: () => void;
  updateProject: (updater: (prev: QuarkProject) => QuarkProject, preserveDirty?: boolean) => void;
  replaceProject: (next: QuarkProject) => void;
  markClean: (snapshot: QuarkProject) => void;
}

const ProjectContext = createContext<ProjectContextValue | null>(null);

export function ProjectProvider({ children }: { children: ReactNode }) {
  const [state, dispatch] = useReducer(projectReducer, undefined, () =>
    openDocument(structuredClone(DEFAULT_PROJECT))
  );
  const undo = useCallback(() => dispatch({ type: "undo" }), []);
  const setProject = useCallback(
    (next: QuarkProject, label = "edit") => dispatch({ type: "edit", update: () => next, label }),
    []
  );
  const updateProject = useCallback(
    (updater: (prev: QuarkProject) => QuarkProject, preserveDirty = false) =>
      dispatch({ type: "edit", update: updater, label: "edit", preserveDirty }),
    []
  );
  const replaceProject = useCallback(
    (next: QuarkProject) => dispatch({ type: "open", project: next }),
    []
  );
  const markClean = useCallback(
    (snapshot: QuarkProject) => dispatch({ type: "saved", snapshot, documentId: state.documentId }),
    [state.documentId]
  );

  const value = useMemo(
    () => ({
      project: state.project,
      dirty: state.project !== state.saved,
      undoLabel: state.history.at(-1)?.label,
      undo,
      setProject,
      updateProject,
      replaceProject,
      markClean,
    }),
    [state, undo, setProject, updateProject, replaceProject, markClean]
  );

  return <ProjectContext.Provider value={value}>{children}</ProjectContext.Provider>;
}

export function useProject(): ProjectContextValue {
  const ctx = useContext(ProjectContext);
  if (!ctx) throw new Error("useProject must be used within a ProjectProvider");
  return ctx;
}
