import type {
  Checkpoint,
  PlaybackRoute,
  QuarkProject,
  RouteAction,
  RouteFact,
  RouteStep,
  VmSnapshot,
} from "../api/types";

export const actionLabels: Record<RouteAction, string> = {
  boot: "First play",
  up: "Up",
  down: "Down",
  left: "Left",
  right: "Right",
  activate: "OK",
  finish: "Advance playback",
};
export const checkpointLabels: Record<Checkpoint, string> = {
  location: "Location",
  focus: "Highlighted button",
  audio: "Audio",
  subtitles: "Subtitles",
};

export function readPlaybackRoutes(value: unknown): PlaybackRoute[] | undefined {
  if (value === undefined) return undefined;
  const ids = new Set<string>();
  if (
    !Array.isArray(value) ||
    !value.every((route) => {
      if (
        !route ||
        typeof route.id !== "string" ||
        ids.has(route.id) ||
        typeof route.name !== "string"
      )
        return false;
      ids.add(route.id);
      return (
        Array.isArray(route.steps) &&
        route.steps.length > 0 &&
        route.steps.every(
          (s: RouteStep, i: number) =>
            s &&
            Object.hasOwn(actionLabels, s.action) &&
            (s.action === "boot") === (i === 0) &&
            s.expect &&
            typeof s.expect === "object" &&
            !Array.isArray(s.expect) &&
            Object.entries(s.expect).every(
              ([k, f]) =>
                Object.hasOwn(checkpointLabels, k) &&
                f &&
                typeof f.key === "string" &&
                typeof f.label === "string"
            )
        ) &&
        route.steps.some((s: RouteStep) => Object.keys(s.expect).length > 0)
      );
    })
  )
    throw new Error("Invalid playback route in the project file.");
  return value;
}

function streamFact(slot?: number, language?: string): RouteFact {
  if (slot === undefined) return { key: "none", label: "No stream" };
  if (!language) return { key: `slot:${slot}`, label: `Track ${slot + 1} (language unspecified)` };
  const code = language.toLowerCase();
  const label = new Intl.DisplayNames(["en"], { type: "language" }).of(code) || code;
  return { key: `lang:${code}`, label };
}

export function observe(
  project: QuarkProject,
  snapshot: VmSnapshot
): Partial<Record<Checkpoint, RouteFact>> {
  const status = snapshot.status;
  if (status.kind === "stopped") return { location: { key: "stopped", label: "Playback stopped" } };
  if (status.kind === "menu") {
    const vts = snapshot.domain === "Vmgm" ? 0 : status.vts;
    const menu = project.menus.filter((m) =>
      vts ? m.domain === "VTSM" && m.vts === vts : m.domain === "VMGM"
    )[status.pgcn - 1];
    const address = `${vts ? "VTS " + vts : "VMGM"} · menu PGC ${status.pgcn}`;
    const button = snapshot.highlightedButton;
    const label = menu?.buttons[button - 1]?.label;
    return {
      location: {
        key: JSON.stringify(["menu", menu?.id ?? address]),
        label: menu?.name || address,
      },
      ...(snapshot.hasButtons === false
        ? {}
        : {
            focus: { key: String(button), label: `Button ${button}${label ? " · " + label : ""}` },
          }),
    };
  }
  const title = project.titles.filter((t) => t.vts === status.vts)[status.title - 1];
  const chapter = snapshot.sprm[7];
  const address = `VTS ${status.vts} · title ${status.title}`;
  const facts: Partial<Record<Checkpoint, RouteFact>> = {
    location: {
      key: JSON.stringify(["title", title?.id ?? address, chapter]),
      label: `${title?.name || address} · chapter ${chapter}`,
    },
  };
  if (snapshot.streams) {
    const s = snapshot.streams;
    facts.audio = streamFact(s.audioSlot, s.audioLanguage);
    facts.subtitles = s.subtitleOn
      ? streamFact(s.subtitleSlot, s.subtitleLanguage)
      : { key: "off", label: "Off" };
  }
  return facts;
}

export interface RouteResult {
  passed: boolean;
  step: number;
  message: string;
}
export async function replayRoute(
  project: QuarkProject,
  route: PlaybackRoute,
  run: (action: RouteAction) => Promise<VmSnapshot>
): Promise<RouteResult> {
  for (const [i, step] of route.steps.entries()) {
    try {
      const facts = observe(project, await run(step.action));
      for (const field of Object.keys(step.expect) as Checkpoint[]) {
        const wanted = step.expect[field]!;
        if (facts[field]?.key !== wanted.key)
          return {
            passed: false,
            step: i + 1,
            message: `${checkpointLabels[field]} expected “${wanted.label}”, reached “${facts[field]?.label ?? "unavailable"}”.`,
          };
      }
    } catch (error) {
      return {
        passed: false,
        step: i + 1,
        message: `${actionLabels[step.action]} · ${String(error)}`,
      };
    }
  }
  return { passed: true, step: route.steps.length, message: "All checkpoints matched." };
}
