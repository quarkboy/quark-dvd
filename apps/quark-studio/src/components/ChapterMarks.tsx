import { useEffect, useRef, useState } from "react";
import { isTauri, quark, type ProjectTitle, type SnapChaptersResult } from "../api/quark";
import { applyChapterMarks } from "../domain/chapterMarks";
import { discChapters } from "../domain/sceneMenus";

interface Props {
  title: ProjectTitle;
  standard: "NTSC" | "PAL";
  apply: (chapters: ProjectTitle["chapters"]) => void;
}
export function ChapterMarks({ title, standard, apply }: Props) {
  const [input, setInput] = useState("");
  const [state, setState] = useState<"idle" | "busy" | "ready">("idle");
  const [result, setResult] = useState<SnapChaptersResult | null>(null);
  const [error, setError] = useState("");
  const [merge, setMerge] = useState(true);
  const request = useRef(0);
  useEffect(
    () => () => {
      request.current++;
    },
    []
  );
  const before = discChapters(title);
  const next = result ? applyChapterMarks(title, result, merge) : before;
  const unchanged =
    next.length === before.length && next.every((c, i) => c.gopIndex === before[i].gopIndex);
  const moved = before.filter((c, i) => next[i]?.gopIndex !== c.gopIndex).length;
  function clear() {
    request.current++;
    setState("idle");
    setResult(null);
    setError("");
  }
  async function preview() {
    const ticket = ++request.current;
    setState("busy");
    setError("");
    setResult(null);
    try {
      const data = await quark.snapChapters(title.videoPath, input, standard);
      if (ticket === request.current) {
        setResult(data);
        setState("ready");
      }
    } catch (err) {
      if (ticket === request.current) {
        setError(String(err));
        setState("idle");
      }
    }
  }
  return (
    <details className="chapter-marks">
      <summary>Import chapter marks</summary>
      <label>
        Frame numbers or source timecodes, one per line
        <textarea
          rows={4}
          title="Paste CellTimes.txt frame numbers or HH:MM:SS:FF / HH:MM:SS.mmm timecodes, one per line"
          placeholder={"0\n00:01:30:00"}
          value={input}
          onChange={(e) => {
            clear();
            setInput(e.target.value);
          }}
        />
      </label>
      <button
        disabled={!isTauri() || !title.videoPath || !input.trim() || state === "busy"}
        onClick={() => void preview()}
      >
        {state === "busy" ? "Reading chapter frames…" : "Preview chapter marks"}
      </button>
      {!title.videoPath && <p>Assign an encoded title video to import chapter marks.</p>}
      {error && <p role="alert">{error}</p>}
      {result && (
        <>
          <table>
            <thead>
              <tr>
                <th>Requested</th>
                <th>Nearest GOP</th>
                <th>Timecode</th>
                <th>Offset</th>
              </tr>
            </thead>
            <tbody>
              {result.chapters.map((c) => (
                <tr key={c.index}>
                  <td>{c.requestedTc}</td>
                  <td>{c.gopIndex}</td>
                  <td>{c.snappedTc}</td>
                  <td>{c.deltaFrames} frames</td>
                </tr>
              ))}
            </tbody>
          </table>
          <label>
            Chapter list
            <select
              title="Choose whether imported marks merge into existing chapters or replace the entire chapter list"
              value={merge ? "merge" : "replace"}
              onChange={(e) => setMerge(e.target.value === "merge")}
            >
              <option value="merge">Keep existing chapters and add new marks</option>
              <option value="replace">Replace chapter list</option>
            </select>
          </label>
          <p role="status">
            {unchanged
              ? "These marks match the existing chapters."
              : `${before.length} chapters → ${next.length} chapters`}
            {moved > 0 &&
              ` · ${moved} existing chapter numbers change destination. Review affected buttons before applying.`}
          </p>
          <button className="primary" disabled={unchanged} onClick={() => apply(next)}>
            Apply chapter marks
          </button>
        </>
      )}
    </details>
  );
}
