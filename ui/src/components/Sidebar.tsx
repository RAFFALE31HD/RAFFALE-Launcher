import { useTranslation } from "react-i18next";

import { SECTIONS, type Section } from "../sections";
import styles from "./Sidebar.module.css";

type Props = {
  current: Section;
  onSelect: (section: Section) => void;
};

export function Sidebar({ current, onSelect }: Props) {
  const { t } = useTranslation();
  const label = (section: Section): string => {
    switch (section) {
      case "home":
        return t("nav.home");
      case "modpacks":
        return t("nav.modpacks");
      case "accounts":
        return t("nav.accounts");
      case "settings":
        return t("nav.settings");
      default: {
        const unreachable: never = section;
        return unreachable;
      }
    }
  };

  return (
    <nav aria-label={t("nav.label")} className={styles.sidebar}>
      <ul className={styles.list}>
        {SECTIONS.map((section) => (
          <li key={section}>
            <button
              type="button"
              className={styles.item}
              aria-current={section === current ? "page" : undefined}
              onClick={() => onSelect(section)}
            >
              {label(section)}
            </button>
          </li>
        ))}
      </ul>
    </nav>
  );
}
