import { useState } from "react";

export interface ProofFrame {
  dataUrl?: string;
  x?: number;
  y?: number;
  width?: number;
  height?: number;
  bytes?: number;
  visiblePixels?: number;
  differentPixels?: number;
  group?: number;
  stream?: number;
  regionTable?: number[];
  pixels?: string;
  colors?: string;
  alpha?: string;
}

export function OverlayRaster({
  frame,
  height,
  background,
}: {
  frame?: ProofFrame;
  height: number;
  background?: string;
}) {
  const [native, setNative] = useState(false);
  return (
    <div className="overlay-raster">
      <label title="Display the DVD overlay at exact 1:1 native pixels instead of scaling to fit">
        <input
          type="checkbox"
          title="Display the DVD overlay at exact 1:1 native pixels instead of scaling to fit"
          checked={native}
          onChange={(e) => setNative(e.target.checked)}
        />{" "}
        Native size (1:1)
      </label>
      <div className="overlay-scroll">
        <svg
          role="img"
          aria-label="DVD overlay at encoded coordinates"
          width={720}
          height={height}
          style={{
            width: native ? 720 : "100%",
            height: "auto",
            display: "block",
            imageRendering: "pixelated",
          }}
          viewBox={`0 0 720 ${height}`}
        >
          {background && (
            <image href={background} width={720} height={height} preserveAspectRatio="none" />
          )}
          {frame?.dataUrl && (
            <image
              href={frame.dataUrl}
              x={frame.x}
              y={frame.y}
              width={frame.width}
              height={frame.height}
            />
          )}
        </svg>
      </div>
    </div>
  );
}
