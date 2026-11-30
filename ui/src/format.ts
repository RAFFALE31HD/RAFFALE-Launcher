import i18n from "./i18n";

const number = new Intl.NumberFormat("fr-FR", { maximumFractionDigits: 1 });

/** Human-readable binary size in French units (o, Ko, Mo, Go). */
export function formatBytes(bytes: number): string {
  const units = [
    ["units.gib", 1024 ** 3],
    ["units.mib", 1024 ** 2],
    ["units.kib", 1024],
  ] as const;
  for (const [key, size] of units) {
    if (bytes >= size) {
      return i18n.t(key, { value: number.format(bytes / size) });
    }
  }
  return i18n.t("units.bytes", { value: number.format(bytes) });
}

/** IPC params are strings; `*Bytes` params are formatted for display. */
export function formatErrorParams(params: Record<string, string>): Record<string, string> {
  const out: Record<string, string> = {};
  for (const [key, value] of Object.entries(params)) {
    const n = Number(value);
    out[key] = key.endsWith("Bytes") && Number.isFinite(n) ? formatBytes(n) : value;
  }
  return out;
}
