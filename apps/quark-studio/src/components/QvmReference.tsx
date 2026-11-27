import { useRef } from "react";
import reference from "../../../../crates/quark-vm/qvm-syntax.html?raw";

export function QvmReference() {
  const dialog = useRef<HTMLDialogElement>(null);
  return (
    <>
      <button type="button" onClick={() => dialog.current?.showModal()}>
        QVM syntax reference
      </button>
      <dialog
        ref={dialog}
        className="qvm-reference"
        aria-label="QVM syntax reference"
        onCancel={(e) => {
          e.preventDefault();
          e.stopPropagation();
          dialog.current?.close();
        }}
      >
        <button type="button" autoFocus onClick={() => dialog.current?.close()}>
          Close reference
        </button>
        <iframe title="QVM language reference" srcDoc={reference} />
      </dialog>
    </>
  );
}
