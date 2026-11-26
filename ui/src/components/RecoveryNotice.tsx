import { useTranslation } from "react-i18next";

import type { RecoveryOutcome } from "../ipc/generated/RecoveryOutcome";
import styles from "./RecoveryNotice.module.css";

type Props = {
  outcome: RecoveryOutcome;
  onDismiss: () => void;
};

/** Tells the player what happened to a data directory move interrupted last session (SC-008). */
export function RecoveryNotice({ outcome, onDismiss }: Props) {
  const { t } = useTranslation();
  const message = outcome === "rolled_back" ? t("recovery.rolled_back") : t("recovery.completed");
  return (
    <div role="status" className={styles.notice}>
      <p className={styles.message}>{message}</p>
      <button type="button" className={styles.dismiss} onClick={onDismiss}>
        {t("recovery.dismiss")}
      </button>
    </div>
  );
}
