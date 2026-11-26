import { useTranslation } from "react-i18next";

import { ComingSoon } from "./ComingSoon";

export function Modpacks() {
  const { t } = useTranslation();
  return <ComingSoon title={t("nav.modpacks")} description={t("placeholder.modpacks")} />;
}
