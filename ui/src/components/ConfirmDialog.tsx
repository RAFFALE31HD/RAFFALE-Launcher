import { type ReactNode, useEffect, useId, useRef } from "react";

import styles from "./ConfirmDialog.module.css";

type Props = {
  title: string;
  confirmLabel: string;
  cancelLabel: string;
  onConfirm: () => void;
  onCancel: () => void;
  children: ReactNode;
};

/** Inline confirmation panel (no native modal: consistent across WebView2/WebKitGTK/WKWebView). */
export function ConfirmDialog({ title, confirmLabel, cancelLabel, onConfirm, onCancel, children }: Props) {
  const titleId = useId();
  const cancelRef = useRef<HTMLButtonElement>(null);

  useEffect(() => {
    // Safe default focus: the non-destructive action.
    cancelRef.current?.focus();
  }, []);

  return (
    <div
      role="alertdialog"
      aria-labelledby={titleId}
      className={styles.dialog}
      onKeyDown={(event) => {
        if (event.key === "Escape") {
          onCancel();
        }
      }}
    >
      <h3 id={titleId} className={styles.title}>
        {title}
      </h3>
      <div className={styles.body}>{children}</div>
      <div className={styles.actions}>
        <button ref={cancelRef} type="button" className={styles.secondary} onClick={onCancel}>
          {cancelLabel}
        </button>
        <button type="button" className={styles.primary} onClick={onConfirm}>
          {confirmLabel}
        </button>
      </div>
    </div>
  );
}
