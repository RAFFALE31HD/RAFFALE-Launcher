import { createInstance, type ParseKeys } from "i18next";
import { initReactI18next } from "react-i18next";

import fr from "./fr.json";

// Single French locale; every player-visible string lives in fr.json (constitution, Principle IX).
export const resources = { fr: { translation: fr } } as const;

// Keys reuse snake_case error codes, so "_" must not act as the context separator.
const CONTEXT_SEPARATOR = "|";

declare module "i18next" {
  interface CustomTypeOptions {
    defaultNS: "translation";
    resources: (typeof resources)["fr"];
    contextSeparator: "|";
  }
}

/** Any valid key of fr.json; a typo or a missing key fails `tsc`. */
export type TranslationKey = ParseKeys;

const i18n = createInstance();

void i18n.use(initReactI18next).init({
  lng: "fr",
  fallbackLng: "fr",
  resources,
  initAsync: false,
  contextSeparator: CONTEXT_SEPARATOR,
  interpolation: { escapeValue: false },
});

export default i18n;
