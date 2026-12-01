import { useState } from "react";
import { encodeAudio, quark, type QuarkProject } from "../api/quark";
import { basename, replaceExt } from "../domain/paths";
import { useProject } from "../state/ProjectContext";
import "./AudioEncoderView.css";

type Format = "ac3" | "mp2" | "lpcm";
type EncodeResult = {
  outputPath: string;
  channels: number;
  bitrateKbps: number;
  sampleRateHz?: number;
  samples?: number;
  bytes: number;
};

interface Props {
  project: QuarkProject;
  standalone?: boolean;
  onBrowse: (
    title: string,
    mode: "file" | "dir",
    initial: string,
    pick: (path: string) => void
  ) => void;
}

const AC3_BITRATES = [64, 80, 96, 112, 128, 160, 192, 224, 256, 320, 384, 448];
const MP2_BITRATES = [96, 128, 160, 192, 224, 256, 320, 384];

export function AudioEncoderView({ project, standalone, onBrowse }: Props) {
  const { updateProject } = useProject();
  const [source, setSource] = useState("");
  const [destination, setDestination] = useState<string>();
  const [format, setFormat] = useState<Format>("ac3");
  const [bitrate, setBitrate] = useState("");
  const [busy, setBusy] = useState(false);
  const [result, setResult] = useState<EncodeResult>();
  const [error, setError] = useState("");

  const ext = format === "lpcm" ? "wav" : format;
  const output = destination ?? (source ? replaceExt(source, ext) : "");
  const hasAsset = !!result && project.assets.some((a) => a.path === result.outputPath);

  function reset() {
    setError("");
    setResult(undefined);
  }

  function changeFormat(next: Format) {
    setFormat(next);
    setBitrate("");
    const nextExt = next === "lpcm" ? "wav" : next;
    setDestination(destination ? replaceExt(destination, nextExt) : undefined);
    reset();
  }

  async function encode() {
    reset();
    if (!output.toLowerCase().endsWith(`.${ext}`)) {
      setError(`Use a .${ext} extension for this output.`);
      return;
    }
    setBusy(true);
    try {
      if (format === "lpcm") {
        setResult(await quark.prepareLpcm(source, output));
      } else {
        setResult(await encodeAudio(source, output, bitrate ? Number(bitrate) : undefined));
      }
    } catch (e) {
      setError(String(e));
    } finally {
      setBusy(false);
    }
  }

  function addAsset() {
    if (!result || hasAsset) return;
    const path = result.outputPath;
    updateProject((prev) => {
      if (prev.assets.some((a) => a.path === path)) return prev;
      return {
        ...prev,
        assets: [
          ...prev.assets,
          {
            id: crypto.randomUUID(),
            path,
            name: basename(path),
            size: result.bytes,
            category: "audio",
            probe: {
              kind: "audio",
              codec: format === "ac3" ? "Ac3" : format === "lpcm" ? "Lpcm" : "Mpeg1",
              sampleRateHz: result.sampleRateHz ?? 48000,
              channels: result.channels,
              bitrateKbps: result.bitrateKbps,
              compliant: true,
            },
          },
        ],
      };
    });
  }

  return (
    <section className="audio-encoder card">
      <h2>Audio Encoder</h2>
      <fieldset disabled={busy}>
        <label htmlFor="audio-master">Source WAV</label>
        <div className="audio-path">
          <input
            id="audio-master"
            title="Path to a 48 kHz (or 96 kHz for LPCM) uncompressed PCM WAV audio file"
            value={source}
            placeholder="48 kHz PCM master"
            onChange={(e) => {
              setSource(e.target.value);
              reset();
            }}
          />
          <button
            type="button"
            className="secondary"
            onClick={() =>
              onBrowse("Select a PCM WAV", "file", source || ".", (p) => {
                setSource(p);
                setDestination(undefined);
                reset();
              })
            }
          >
            Browse…
          </button>
        </div>

        <div className="audio-options">
          <label>
            Format
            <select
              title="Output DVD audio codec: AC-3 (universal, supports 5.1), MP2 (PAL standard stereo/mono), or LPCM (lossless)"
              value={format}
              onChange={(e) => changeFormat(e.target.value as Format)}
            >
              <option value="ac3">AC-3</option>
              <option value="mp2">MPEG-1 Layer II (MP2)</option>
              <option value="lpcm">LPCM (Lossless DVD WAV)</option>
            </select>
          </label>
          <label>
            Bitrate
            <select
              title="Encoded audio bitrate in kb/s (Automatic picks a standard rate based on mono, stereo, or 5.1 channels)"
              disabled={format === "lpcm"}
              value={bitrate}
              onChange={(e) => {
                setBitrate(e.target.value);
                reset();
              }}
            >
              <option value="">
                {format === "lpcm"
                  ? "Uncompressed PCM (≤ 6144 kb/s)"
                  : "Automatic by channel count"}
              </option>
              {format !== "lpcm" &&
                (format === "ac3" ? AC3_BITRATES : MP2_BITRATES).map((n) => (
                  <option key={n} value={n}>
                    {n} kb/s
                  </option>
                ))}
            </select>
          </label>
        </div>

        <small>
          {format === "ac3"
            ? "Mono, stereo, or 5.1. Surround WAV files must include speaker assignments."
            : format === "lpcm"
              ? "Validates 48/96 kHz, 16/20/24-bit PCM WAV for lossless DVD-Video LPCM muxing."
              : "Mono or stereo. For an NTSC title, include an AC-3 or LPCM track as well."}
        </small>

        <label htmlFor="audio-output">Output file</label>
        <div className="audio-path">
          <input
            id="audio-output"
            title="Destination file path for the prepared DVD audio stream"
            value={output}
            placeholder={`Soundtrack.${ext}`}
            onChange={(e) => {
              setDestination(e.target.value);
              reset();
            }}
          />
          <button
            type="button"
            className="secondary"
            onClick={() =>
              onBrowse(
                "Select output directory",
                "dir",
                output.replace(/[^\\/]+$/, "") || ".",
                (p) => {
                  const sep = p.includes("\\") ? "\\" : "/";
                  const fileName = output ? basename(output) : `soundtrack.${format}`;
                  setDestination(`${p.replace(/[\\/]+$/, "")}${sep}${fileName}`);
                  reset();
                }
              )
            }
          >
            Directory…
          </button>
        </div>

        <button
          type="button"
          className="primary"
          disabled={!source.trim() || !output.trim()}
          onClick={() => void encode()}
        >
          {busy ? "Encoding…" : "Encode audio"}
        </button>
      </fieldset>

      {error && <p role="alert">{error}</p>}

      {result && (
        <div role="status">
          <p>
            Encoded {result.outputPath} ·{" "}
            {result.channels === 6 ? "5.1" : result.channels === 2 ? "Stereo" : "Mono"} ·{" "}
            {result.bitrateKbps} kb/s
          </p>
          {!standalone && (
            <button type="button" className="secondary" disabled={hasAsset} onClick={addAsset}>
              {hasAsset ? "In Asset Library" : "Add to Asset Library"}
            </button>
          )}
        </div>
      )}
    </section>
  );
}
