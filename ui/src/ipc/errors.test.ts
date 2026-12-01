import { describe, expect, it } from "vitest";

import i18n from "../i18n";
import { ALL_ERROR_CODES_LISTED, LauncherError, errorMessage, toLauncherError } from "./errors";

describe("toLauncherError", () => {
  it("keeps a known code and its string params", () => {
    const err = toLauncherError({ code: "browser_open_failed", params: { url: "https://x.com/a", n: 1 } });
    expect(err.ipc).toEqual({ code: "browser_open_failed", params: { url: "https://x.com/a" } });
  });

  it("maps unknown shapes to internal", () => {
    expect(toLauncherError("boom").ipc.code).toBe("internal");
    expect(toLauncherError({ code: "not_a_code" }).ipc.code).toBe("internal");
  });

  it("passes LauncherError through", () => {
    const err = new LauncherError({ code: "data_dir_same", params: {} });
    expect(toLauncherError(err)).toBe(err);
  });
});

describe("errorMessage", () => {
  it("covers every code", () => {
    expect(ALL_ERROR_CODES_LISTED).toBe(true);
  });

  it("returns French text, never the raw key", () => {
    const text = errorMessage(i18n.t, { code: "internal", params: {} }, {});
    expect(text).toMatch(/erreur inattendue/);
  });
});

describe("account error mappings", () => {
  it.each([
    ["minecraft_java_not_owned", /Minecraft Java Edition/],
    ["minecraft_profile_missing", /Créez votre profil/],
    ["xbox_parental_consent_required", /parent ou responsable/],
    ["xbox_region_unavailable", /région/],
    ["xbox_profile_missing", /profil Xbox/],
    ["app_not_approved", /support RAFFALE/],
    ["network_unavailable", /connexion Internet/],
  ] as const)("provides actionable French guidance for %s", (code, match) => {
    expect(errorMessage(i18n.t, { code, params: {} }, {})).toMatch(match);
  });
});

describe("catalog error mappings", () => {
  it("shows update guidance for future catalog and manifest schemas", () => {
    for (const code of ["catalog_schema_unsupported", "manifest_schema_unsupported"] as const) {
      const params = { direction: "newer" };
      expect(errorMessage(i18n.t, { code, params }, params)).toBe("Mettez à jour le launcher");
    }
  });

  it("keeps signature and path errors distinct", () => {
    expect(errorMessage(i18n.t, { code: "catalog_signature_invalid", params: {} }, {})).toMatch(/signature/);
    expect(errorMessage(i18n.t, { code: "manifest_unsafe_path", params: {} }, {})).toMatch(/emplacement/);
  });
});
