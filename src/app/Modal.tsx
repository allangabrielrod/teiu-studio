import { useEffect, type ReactNode } from "react";

export function Modal({ label, onClose, children, width }: { label: string; onClose(): void; children: ReactNode; width?: number }) {
  useEffect(() => {
    const close = (e: KeyboardEvent) => e.key === "Escape" && onClose();
    window.addEventListener("keydown", close);
    return () => window.removeEventListener("keydown", close);
  }, [onClose]);
  return (
    <div className="veil">
      <div className="dlg" role="alertdialog" aria-modal="true" aria-label={label} style={{ width }}>
        {children}
      </div>
    </div>
  );
}
