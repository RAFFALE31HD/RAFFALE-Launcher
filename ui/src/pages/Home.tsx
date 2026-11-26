import { useTranslation } from "react-i18next";

import logoUrl from "../assets/logo-placeholder.svg";
import { SocialLinks } from "../components/SocialLinks";
import styles from "./Home.module.css";
import page from "./Page.module.css";

export function Home() {
  const { t } = useTranslation();
  return (
    <section className={page.page}>
      <header className={styles.hero}>
        <img className={styles.logo} src={logoUrl} alt={t("home.logoAlt")} width={96} height={96} />
        <div>
          <h1 className={page.title}>{t("app.name")}</h1>
          <p className={styles.subtitle}>{t("home.subtitle")}</p>
        </div>
      </header>
      <SocialLinks />
    </section>
  );
}
