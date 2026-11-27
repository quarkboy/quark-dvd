import { useState } from "react";
import { encodeAudio, type QuarkProject } from "../api/quark";
import "./AudioEncoderView.css";

type Format = "ac3" | "mp2";
type Result = Awaited<ReturnType<typeof encodeAudio>>;
interface Props {
  project: QuarkProject;
  onChangeProject: (project: QuarkProject) => void;
  onBrowse: (title: string, mode: "file" | "dir", initial: string, pick: (path: string) => void) => void;
}

function withExtension(path: string, format: Format) {
  return path ? path.replace(/\.[^./\\]+$/, "") + "." + format : "";
}

export function AudioEncoderView({project, onChangeProject, onBrowse}: Props) {
  const [source, setSource] = useState("");
  const [destination, setDestination] = useState<string>();
  const [format, setFormat] = useState<Format>("ac3");
  const [bitrate, setBitrate] = useState("");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<Result>();
  const [error, setError] = useState("");
  const output = destination ?? withExtension(source, format);
  const hasAsset = !!result && project.assets.some(a => a.path === result.outputPath);

  function reset() { setError(""); setResult(undefined); }
  function changeFormat(next: Format) {
    setFormat(next); setBitrate(""); setDestination(destination ? withExtension(destination, next) : undefined); reset();
  }
  async function encode() {
    reset();
    if (!output.toLowerCase().endsWith("." + format)) {
      setError("Use a ." + format + " extension for this output."); return;
    }
    setBusy(true);
    try { setResult(await encodeAudio(source, output, bitrate ? Number(bitrate) : undefined)); }
    catch (e) { setError(String(e)); }
    finally { setBusy(false); }
  }
  function addAsset() {
    if (!result || hasAsset) return;
    const path = result.outputPath;
    onChangeProject({...project, assets: [...project.assets, {
      id: crypto.randomUUID(), path, name: path.split(/[\\/]/).pop() || path, size: result.bytes,
      category: "audio", probe: {kind: "audio", codec: format === "ac3" ? "Ac3" : "Mpeg1",
        sampleRateHz: 48000, channels: result.channels, bitrateKbps: result.bitrateKbps, compliant: true},
    }]});
  }

  return <section className="audio-encoder card">
    <h2>Audio Encoder</h2>
    <fieldset disabled={busy}>
      <label htmlFor="audio-master">Source WAV</label>
      <div className="audio-path"><input id="audio-master" value={source} placeholder="48 kHz PCM master"
        onChange={e => {setSource(e.target.value); reset();}}/>
        <button className="secondary" onClick={() => onBrowse("Select a PCM WAV", "file", source || ".", p => {
          setSource(p); setDestination(undefined); reset();
        })}>Browse…</button></div>
      <div className="audio-options">
        <label>Format<select value={format} onChange={e => changeFormat(e.target.value as Format)}>
          <option value="ac3">AC-3</option><option value="mp2">MPEG-1 Layer II (MP2)</option></select></label>
        <label>Bitrate<select value={bitrate} onChange={e => {setBitrate(e.target.value); reset();}}>
          <option value="">Automatic by channel count</option>
          {(format === "ac3" ? [96,128,192,224,256,320,384,448] : [96,128,160,192,224,256,320,384]).map(n =>
            <option key={n} value={n}>{n} kb/s</option>)}</select></label>
      </div>
      <small>{format === "ac3" ? "Mono, stereo, or 5.1. Surround WAV files must include speaker assignments." :
        "Mono or stereo. For an NTSC title, include an AC-3 or LPCM track as well."}</small>
      <label htmlFor="audio-output">Output file</label>
      <div className="audio-path"><input id="audio-output" value={output} placeholder={"Soundtrack." + format}
        onChange={e => {setDestination(e.target.value); reset();}}/>
        <button className="secondary" onClick={() => onBrowse("Select output directory", "dir", output.replace(/[^\\/]+$/, "") || ".", p => {
          setDestination(p.replace(/[\\/]+$/, "") + "/" + (output.split(/[\\/]/).pop() || "soundtrack." + format)); reset();
        })}>Directory…</button></div>
      <button className="primary" disabled={!source.trim() || !output.trim()} onClick={encode}>{busy ? "Encoding…" : "Encode audio"}</button>
    </fieldset>
    {error && <p role="alert">{error}</p>}
    {result && <div role="status"><p>Encoded {result.outputPath} · {result.channels === 6 ? "5.1" : result.channels === 2 ? "Stereo" : "Mono"} · {result.bitrateKbps} kb/s</p>
      <button className="secondary" disabled={hasAsset} onClick={addAsset}>{hasAsset ? "In Asset Library" : "Add to Asset Library"}</button></div>}
  </section>;
}
