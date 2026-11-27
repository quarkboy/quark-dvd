import type { QuarkProject } from "../api/types";

export interface ProjectState {
  documentId: number;
  project: QuarkProject;
  saved: QuarkProject;
  history: Array<{ project: QuarkProject; label: string }>;
}
export const openDocument = (project: QuarkProject, documentId = 0): ProjectState => ({
  project,
  saved: project,
  history: [],
  documentId,
});

type Action =
  | { type: "open"; project: QuarkProject }
  | {
      type: "edit";
      update: (p: QuarkProject) => QuarkProject;
      label: string;
      preserveDirty?: boolean;
    }
  | { type: "saved"; snapshot: QuarkProject; documentId: number }
  | { type: "undo" };

export function projectReducer(state: ProjectState, action: Action): ProjectState {
  switch (action.type) {
    case "open":
      return openDocument(action.project, state.documentId + 1);
    case "saved": {
      if (action.documentId !== state.documentId) return state;
      return { ...state, saved: action.snapshot };
    }
    case "edit": {
      const project = action.update(state.project);
      if (project === state.project) return state;
      if (action.preserveDirty)
        return { ...state, project, saved: state.project === state.saved ? project : state.saved };
      const history = [
        ...state.history.slice(-49),
        { project: state.project, label: action.label },
      ];
      return { ...state, project, history };
    }
    case "undo": {
      const previous = state.history.at(-1);
      return previous
        ? { ...state, project: previous.project, history: state.history.slice(0, -1) }
        : state;
    }
  }
}
