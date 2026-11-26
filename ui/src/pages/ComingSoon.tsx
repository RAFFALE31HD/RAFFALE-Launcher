import { useTranslation } from "react-i18next";

import styles from "./Page.module.css";

type Props = {
  title: string;
  description: string;
};

/** Placeholder for sections delivered by later features (FR-003): no non-functional control. */
export function ComingSoon({ title, description }: Props) {
  const { t } = useTranslation();
  return (
    <section className={styles.page}>
      <h1 className={styles.title}>{title}</h1>
      <div className={styles.placeholder}>
        <p className={styles.placeholderTitle}>{t("placeholder.comingSoon")}</p>
        <p>{description}</p>
      </div>
    </section>
  );
}
