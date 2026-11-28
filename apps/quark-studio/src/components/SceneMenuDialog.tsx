import { useState } from "react";
import {
  decodeChapterStill,
  quark,
  type ProjectMenu,
  type ProjectTitle,
  type QuarkProject,
} from "../api/quark";
import {
  authoredFocus,
  chapterJump,
  discChapters,
  menuDomain,
  scenePages,
} from "../domain/sceneMenus";
import { useFileBrowser } from "../state/FileBrowserContext";
import { Modal } from "../ui/primitives";

import { canvasRgb } from "../domain/stillMenu";

async function drawPage(
  menu: ProjectMenu,
  title: ProjectTitle,
  height: number,
  thumbnails: boolean
) {
  const canvas = document.createElement("canvas");
  canvas.width = 720;
  canvas.height = height;
  const ctx = canvas.getContext("2d");
  if (!ctx) throw new Error("Unable to draw the scene artwork.");
  ctx.fillStyle = "#102735";
  ctx.fillRect(0, 0, 720, height);
  ctx.fillStyle = "white";
  ctx.font = "bold 24px sans-serif";
  ctx.fillText(menu.name, 50, 40, 620);
  const chapters = discChapters(title);
  for (const b of menu.buttons) {
    const w = b.x2 - b.x1,
      h = b.y2 - b.y1;
    ctx.fillStyle = "#294957";
    ctx.fillRect(b.x1, b.y1, w, h);
    const target = chapterJump(b.command);
    if (target && thumbnails) {
      const gop = chapters[target.part - 1].gopIndex;
      const image = new Image();
      try {
        image.src = await decodeChapterStill(title.videoPath, gop);
        await image.decode();
      } catch {
        throw new Error(
          `Could not read chapter ${target.part} at GOP ${gop}. Check the title media or choose text-only artwork.`
        );
      }
      // A half-D1 source still occupies the full DVD display width.
      const scale = Math.min(w / 720, (h - 29) / height);
      const width = 720 * scale,
        thumbHeight = height * scale;
      ctx.drawImage(
        image,
        b.x1 + (w - width) / 2,
        b.y1 + (h - 29 - thumbHeight) / 2,
        width,
        thumbHeight
      );
    }
    ctx.fillStyle = "white";
    ctx.font = "18px sans-serif";
    ctx.fillText(b.label, b.x1 + 9, b.y2 - 8, w - 18);
  }
  return canvasRgb(ctx);
}

interface Props {
  project: QuarkProject;
  title: ProjectTitle;
  onClose: () => void;
  onCreate: (project: QuarkProject, firstMenuId: string) => void;
}

export function SceneMenuDialog({ project, title, onCreate, onClose }: Props) {
  const parents = project.menus.filter(
    (m) => m.domain === "VTSM" && m.vts === title.vts && m.buttons.length
  );
  const [parentId, setParentId] = useState(
    parents.find((m) => m.menuId === 3)?.id ?? parents[0]?.id ?? ""
  );
  const [buttonId, setButtonId] = useState("");
  const [focus, setFocus] = useState("");
  const [perPage, setPerPage] = useState(4);
  const [thumbs, setThumbs] = useState(Boolean(title.videoPath));
  const [folder, setFolder] = useState("");
  const [progress, setProgress] = useState("");
  const [error, setError] = useState("");
  const { pick } = useFileBrowser();
  const parent = parents.find((m) => m.id === parentId);
  const entry = parent?.buttons.find((b) => String(b.id) === buttonId);
  const count = discChapters(title).length;
  const generate = async () => {
    if (!parent || !entry || !folder.trim() || progress) return;
    setError("");
    try {
      const pages = scenePages(project, title, parent, perPage);
      const rgb: string[] = [];
      for (const page of pages) {
        setProgress(`Drawing page ${rgb.length + 1} of ${pages.length}…`);
        rgb.push(
          await drawPage(page, title, project.settings.standard === "PAL" ? 576 : 480, thumbs)
        );
      }
      setProgress("Encoding menu artwork…");
      const { paths } = await quark.writeScenePages(
        folder.trim(),
        project.settings.standard,
        project.settings.aspect,
        rgb
      );
      if (paths.length !== pages.length)
        throw new Error("The artwork encoder returned an incomplete set of pages.");
      const first = menuDomain(project, parent).length + 1;
      const menus = project.menus.map((m) =>
        m.id === parent.id
          ? {
              ...m,
              preScript: focus ? `set_hl_btn(${focus});` : m.preScript,
              buttons: m.buttons.map((b) =>
                b.id === entry.id ? { ...b, command: `link_pgcn(${first});` } : b
              ),
            }
          : m
      );
      onCreate(
        { ...project, menus: [...menus, ...pages.map((p, i) => ({ ...p, videoPath: paths[i] }))] },
        pages[0].id
      );
    } catch (e) {
      setError(String(e));
    } finally {
      setProgress("");
    }
  };
  return (
    <Modal
      title="Create scene menu"
      onClose={() => {
        if (!progress) onClose();
      }}
    >
      <p>
        {title.name} · VTS {title.vts} · {count} chapter(s)
      </p>
      <fieldset className="scene-form" disabled={!!progress}>
        <label>
          Parent menu
          <select
            title="Existing menu that will link to the generated scene selection pages"
            value={parentId}
            onChange={(e) => {
              setParentId(e.target.value);
              setButtonId("");
              setFocus("");
            }}
          >
            {parents.map((m) => (
              <option key={m.id} value={m.id}>
                {m.name}
              </option>
            ))}
          </select>
        </label>
        <label>
          Entry button
          <select
            title="Button on the parent menu that will open the first scene selection page"
            value={buttonId}
            onChange={(e) => setButtonId(e.target.value)}
          >
            <option value="">Choose the button to link</option>
            {parent?.buttons.map((b) => (
              <option key={b.id} value={b.id}>
                {b.id} · {b.label}
              </option>
            ))}
          </select>
        </label>
        {entry && (
          <small>
            Replaces the destination of “{entry.label}”. Back returns to “{parent?.name}”.
          </small>
        )}
        {parent && authoredFocus(parent) !== null && (
          <label>
            Parent highlight on entry and return
            <select
              title="Which button should be highlighted when returning to the parent menu"
              value={focus}
              onChange={(e) => setFocus(e.target.value)}
            >
              <option value="">Keep current (button {authoredFocus(parent)})</option>
              {parent.buttons.map((b) => (
                <option key={b.id} value={b.id}>
                  {b.id} · {b.label}
                </option>
              ))}
            </select>
          </label>
        )}
        {!parent && (
          <p>Add a menu with a button in title set {title.vts} to provide an entry point.</p>
        )}
        <label>
          Chapters per page
          <select
            title="Number of chapter buttons placed on each generated scene selection page"
            value={perPage}
            onChange={(e) => setPerPage(Number(e.target.value))}
          >
            <option>4</option>
            <option>6</option>
          </select>
        </label>
        <label title="Extract a frame thumbnail from each chapter's starting GOP onto the scene menu buttons">
          <input
            type="checkbox"
            title="Extract a frame thumbnail from each chapter's starting GOP onto the scene menu buttons"
            checked={thumbs}
            disabled={!title.videoPath}
            onChange={(e) => setThumbs(e.target.checked)}
          />{" "}
          Include chapter stills
        </label>
        <label>
          Artwork folder
          <input
            title="Folder where the generated scene menu background .m2v files will be saved"
            value={folder}
            onChange={(e) => setFolder(e.target.value)}
            placeholder="Folder for generated menu videos"
          />
        </label>
        <button
          type="button"
          className="secondary"
          onClick={async () => {
            const chosen = await pick({
              title: "Choose scene artwork folder",
              mode: "dir",
              initialPath: folder || undefined,
            });
            if (chosen) setFolder(chosen);
          }}
        >
          Browse for folder…
        </button>
      </fieldset>
      {error && <p role="alert">{error}</p>}
      <div className="scene-actions">
        <span role="status">{progress || `${Math.ceil(count / perPage)} menu page(s)`}</span>
        <button
          className="primary"
          disabled={!entry || !folder.trim() || !!progress}
          onClick={generate}
        >
          Create and link pages
        </button>
      </div>
    </Modal>
  );
}
