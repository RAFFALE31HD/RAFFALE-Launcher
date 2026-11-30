import { useTranslation } from "react-i18next";

import { ComingSoon } from "./ComingSoon";

export function Accounts() {
  const { t } = useTranslation();
  return <ComingSoon title={t("nav.accounts")} description={t("placeholder.accounts")} />;
}
