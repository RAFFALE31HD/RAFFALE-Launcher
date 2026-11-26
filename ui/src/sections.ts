/** The four sections of the sidebar, in display order (FR-002). No router: research R6. */
export const SECTIONS = ["home", "modpacks", "accounts", "settings"] as const;

export type Section = (typeof SECTIONS)[number];
