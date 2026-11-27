import { useEffect, useState } from "react";
import { decodeChapterStill, type ProjectTitle } from "../api/quark";
import { discChapters } from "../domain/sceneMenus";

export function ChapterLanding({
  title,
  part,
  aspect,
  onBack,
  onEdit,
}: {
  title: ProjectTitle;
  part: number;
  aspect: string;
  onBack: () => void;
  onEdit: (gop: number) => void;
}) {
  const chapter = discChapters(title)[part - 1];
  const [frame, setFrame] = useState("");
  const [error, setError] = useState("");
  useEffect(() => {
    let current = true;
    setFrame("");
    setError("");
    if (title.videoPath)
      decodeChapterStill(title.videoPath, chapter.gopIndex)
        .then((url) => {
          if (current) setFrame(url);
        })
        .catch(() => {
          if (current) setError("Chapter still unavailable.");
        });
    return () => {
      current = false;
    };
  }, [title.videoPath, chapter.gopIndex]);
  return (
    <section className="card chapter-landing">
      <div className="section-label">Remote destination</div>
      <h2>
        {title.name} · {chapter.name || `Chapter ${part}`}
      </h2>
      {frame && (
        <img
          src={frame}
          style={{ aspectRatio: aspect === "16:9" ? "16 / 9" : "4 / 3" }}
          alt={`Start of chapter ${part}`}
        />
      )}
      <p>
        Chapter {part} · GOP {chapter.gopIndex}
        {error && ` · ${error}`}
      </p>
      <div className="scene-actions">
        <button onClick={onBack}>Back to menu preview</button>
        <button className="primary" onClick={() => onEdit(chapter.gopIndex)}>
          Open chapter in Titles
        </button>
      </div>
    </section>
  );
}
