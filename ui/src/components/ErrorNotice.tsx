import { type ReactNode, useState } from "react";
import { useTranslation } from "react-i18next";

import { formatErrorParams } from "../format";
import { errorMessage } from "../ipc/errors";
import type { IpcError } from "../ipc/generated/IpcError";
import styles from "./ErrorNotice.module.css";

type Props = {
  error: IpcError;
  /** Extra details shown under the message (e.g. an address to copy). */
  children?: ReactNode;
};

/** French message first, then the stable code in a secondary style with a copy action (FR-010a). */
export function ErrorNotice({ error, children }: Props) {
  const { t } = useTranslation();
  const [copied, setCopied] = useState(false);

  const copyCode = async () => {
    try {
      await navigator.clipboard.writeText(error.code);
      setCopied(true);
    } catch {
      setCopied(false);
    }
  };

  return (
    <div role="alert" className={styles.notice}>
      <p className={styles.message}>
        {errorMessage(t, error, formatErrorParams(error.params))}
      </p>
      {children === undefined ? null : <div className={styles.details}>{children}</div>}
      <p className={styles.code}>
        <span>{t("errorNotice.codeLabel", { code: error.code })}</span>
        <button type="button" className={styles.copy} onClick={() => void copyCode()}>
          {t("errorNotice.copyCode")}
        </button>
        {copied ? <span aria-live="polite">{t("errorNotice.codeCopied")}</span> : null}
      </p>
    </div>
  );
}
