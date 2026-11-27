import { useEffect, useRef, useState } from "react";
import { quark, type BuildProgress, type QuarkProject } from "../api/quark";
import { rememberBuild, type BuiltDisc, type ButtonSelection } from "../domain/buildTest";

export interface ActiveDiscBuild {
  id: string;
  projectName: string;
  progress: BuildProgress;
}

export function useDiscBuild(
  document: string,
  epoch: number,
  receive: (record: BuiltDisc) => void,
  status: (message: string) => void
) {
  const [active, setActive] = useState<ActiveDiscBuild | null>(null);
  const running = useRef("");
  const latest = useRef({ epoch, document });
  latest.current = { epoch, document };
  const id = active?.id;
  useEffect(() => {
    if (!id) return;
    let live = true;
    let timer = 0;
    async function poll() {
      try {
        const progress = await quark.buildStatus();
        if (live && progress.id === id) {
          setActive((job) => (job?.id === progress.id && job ? { ...job, progress } : job));
        }
      } catch {
        /* The build promise carries terminal errors. Retry transient status failures. */
      }
      if (live) timer = window.setTimeout(poll, 400);
    }
    void poll();
    return () => {
      live = false;
      window.clearTimeout(timer);
    };
  }, [id]);
  async function start(
    project: QuarkProject,
    reference: string,
    selection: ButtonSelection | null
  ) {
    if (running.current) throw new Error("Another disc build is running.");
    const jobId = crypto.randomUUID();
    running.current = jobId;
    setActive({ id: jobId, projectName: project.meta.name, progress: { stage: "Preparing disc" } });
    try {
      const report = await quark.buildDisc(project, reference, document, jobId);
      const record = { project, report, completed: Date.now(), selection };
      rememberBuild(document, record);
      // Save As can assign a project filename while its first build is running.
      if (latest.current.epoch === epoch || (document && latest.current.document === document)) {
        rememberBuild(latest.current.document, record);
        receive(record);
      }
      status(`Built ${project.meta.name} · ${report.isoPath || report.videoTsDir}`);
      return record;
    } catch (err) {
      status(`${project.meta.name} · ${String(err)}`);
      throw err;
    } finally {
      running.current = "";
      setActive(null);
    }
  }
  async function cancel() {
    if (!id) return;
    try {
      const { accepted } = await quark.cancelBuild(id);
      if (accepted)
        setActive((job) =>
          job?.id === id ? { ...job, progress: { ...job.progress, cancelled: true } } : job
        );
    } catch (err) {
      status(String(err));
    }
  }
  return { active, start, cancel };
}
