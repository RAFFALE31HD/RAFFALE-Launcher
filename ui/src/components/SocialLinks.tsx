import { useEffect, useId, useState } from "react";
import { useTranslation } from "react-i18next";

import { socialLinkOpen, socialLinksList } from "../ipc/commands";
import { LauncherError, toLauncherError } from "../ipc/errors";
import type { SocialLinkView } from "../ipc/generated/SocialLinkView";
import { ErrorNotice } from "./ErrorNotice";
import styles from "./SocialLinks.module.css";

/** Team-maintained social links; opened by id in the system browser (FR-005..FR-008). */
export function SocialLinks() {
  const { t } = useTranslation();
  const [links, setLinks] = useState<SocialLinkView[]>([]);
  const [error, setError] = useState<LauncherError | null>(null);
  const titleId = useId();

  useEffect(() => {
    let active = true;
    socialLinksList()
      .then((list) => {
        if (active) {
          setLinks(list);
        }
      })
      .catch(() => {
        // The list is static and embedded; on failure the section simply stays hidden.
      });
    return () => {
      active = false;
    };
  }, []);

  const open = async (id: string) => {
    setError(null);
    try {
      await socialLinkOpen(id);
    } catch (raw) {
      setError(toLauncherError(raw));
    }
  };

  // U3: no heading or placeholder when the team has not configured any link.
  if (links.length === 0) {
    return null;
  }

  const failedUrl = error?.ipc.code === "browser_open_failed" ? error.ipc.params["url"] : undefined;

  return (
    <section aria-labelledby={titleId} className={styles.section}>
      <h2 id={titleId} className={styles.title}>
        {t("social.title")}
      </h2>
      <ul aria-labelledby={titleId} className={styles.list}>
        {links.map((link) => (
          <li key={link.id}>
            <button type="button" className={styles.link} onClick={() => void open(link.id)}>
              {t(link.labelKey, { defaultValue: link.id })}
            </button>
          </li>
        ))}
      </ul>
      {error === null ? null : (
        <ErrorNotice error={error.ipc}>{failedUrl === undefined ? null : <code>{failedUrl}</code>}</ErrorNotice>
      )}
    </section>
  );
}
