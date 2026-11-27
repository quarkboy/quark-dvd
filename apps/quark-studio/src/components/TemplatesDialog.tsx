import type { ProjectTemplateInfo } from "../api/quark";
import { Modal } from "../ui/primitives";

interface TemplatesDialogProps {
  templates: ProjectTemplateInfo[];
  onSelect: (tpl: ProjectTemplateInfo) => void;
  onClose: () => void;
}

export function TemplatesDialog({ templates, onSelect, onClose }: TemplatesDialogProps) {
  return (
    <Modal title="Project Templates" onClose={onClose} width={620}>
      <div style={{ display: "grid", gap: 8 }}>
        {templates.length === 0 ? (
          <div style={{ color: "var(--muted)", fontSize: 12 }}>No bundled templates found.</div>
        ) : (
          templates.map((tpl) => (
            <button
              key={tpl.id}
              type="button"
              className="inset-panel"
              style={{
                textAlign: "left",
                cursor: "pointer",
                display: "grid",
                gap: 4,
                color: "var(--text)",
              }}
              onClick={() => onSelect(tpl)}
            >
              <div
                style={{
                  display: "flex",
                  justifyContent: "space-between",
                  alignItems: "center",
                  gap: 8,
                }}
              >
                <strong style={{ fontSize: 13 }}>{tpl.name}</strong>
                <span className="badge ok">
                  {tpl.standard} · {tpl.aspect}
                </span>
              </div>
              <div style={{ fontSize: 11.5, color: "var(--muted)", lineHeight: 1.4 }}>
                {tpl.description}
              </div>
            </button>
          ))
        )}
      </div>
    </Modal>
  );
}
