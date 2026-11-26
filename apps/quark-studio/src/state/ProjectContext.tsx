/** Reducer-backed ProjectContext supporting functional `update(fn)` updates and dirty tracking. */

import { createContext, type ReactNode, useCallback, useContext, useMemo, useReducer } from "react";
import type { QuarkProject } from "../api/types";
import { DEFAULT_PROJECT } from "../domain/project";

interface ProjectState {
  project: QuarkProject;
  dirty: boolean;
}

type ProjectAction =
  | { type: "replace"; project: QuarkProject; dirty?: boolean }
  | { type: "update"; preserveDirty?: boolean; updater: (prev: QuarkProject) => QuarkProject }
  | { type: "markClean"; snapshot: QuarkProject };

function projectReducer(state: ProjectState, action: ProjectAction): ProjectState {
  switch (action.type) {
    case "replace":
      return { project: action.project, dirty: action.dirty ?? false };
    case "update":
      return { project: action.updater(state.project), dirty: action.preserveDirty ? state.dirty : true };
    case "markClean":
      return state.dirty && state.project === action.snapshot ? { ...state, dirty: false } : state;
  }
}

export interface ProjectContextValue {
  project: QuarkProject;
  dirty: boolean;
  setProject: (next: QuarkProject) => void;
  updateProject: (updater: (prev: QuarkProject) => QuarkProject, preserveDirty?: boolean) => void;
  replaceProject: (next: QuarkProject) => void;
  markClean: (snapshot: QuarkProject) => void;
}

const ProjectContext = createContext<ProjectContextValue | null>(null);

export function ProjectProvider({ children }: { children: ReactNode }) {
  const [state, dispatch] = useReducer(projectReducer, undefined, () => ({
    project: structuredClone(DEFAULT_PROJECT),
    dirty: false,
  }));

  const setProject = useCallback(
    (next: QuarkProject) => dispatch({ type: "replace", project: next, dirty: true }),
    []
  );
  const updateProject = useCallback(
    (updater: (prev: QuarkProject) => QuarkProject, preserveDirty = false) => dispatch({ type: "update", updater, preserveDirty }),
    []
  );
  const replaceProject = useCallback(
    (next: QuarkProject) => dispatch({ type: "replace", project: next, dirty: false }),
    []
  );
  const markClean = useCallback((snapshot: QuarkProject) => dispatch({ type: "markClean", snapshot }), []);

  const value = useMemo(
    () => ({
      project: state.project,
      dirty: state.dirty,
      setProject,
      updateProject,
      replaceProject,
      markClean,
    }),
    [state.project, state.dirty, setProject, updateProject, replaceProject, markClean]
  );

  return <ProjectContext.Provider value={value}>{children}</ProjectContext.Provider>;
}

export function useProject(): ProjectContextValue {
  const ctx = useContext(ProjectContext);
  if (!ctx) throw new Error("useProject must be used within a ProjectProvider");
  return ctx;
}
