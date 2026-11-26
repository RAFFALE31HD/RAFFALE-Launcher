import type { TFunction } from "i18next";

import type { ErrorCode } from "./generated/ErrorCode";
import type { IpcError } from "./generated/IpcError";

const ERROR_CODES = [
  "memory_out_of_range",
  "data_dir_same",
  "data_dir_nested",
  "data_dir_not_empty",
  "data_dir_not_writable",
  "data_dir_insufficient_space",
  "data_dir_move_failed",
  "data_dir_move_in_progress",
  "data_dir_state_invalid",
  "social_link_unknown",
  "browser_open_failed",
  "logs_folder_open_failed",
  "internal",
] as const satisfies readonly ErrorCode[];

// Compile-time guard: a code added in the core but missing above fails `tsc`.
type MissingCodes = Exclude<ErrorCode, (typeof ERROR_CODES)[number]>;
export const ALL_ERROR_CODES_LISTED: [MissingCodes] extends [never] ? true : never = true;

/** French message of an IPC error (FR-010). The switch is exhaustive: a new code fails `tsc`. */
export function errorMessage(t: TFunction, error: IpcError, params: Record<string, string>): string {
  switch (error.code) {
    case "memory_out_of_range":
      return t("errors.memory_out_of_range");
    case "data_dir_same":
      return t("errors.data_dir_same");
    case "data_dir_nested":
      return t("errors.data_dir_nested");
    case "data_dir_not_empty":
      return t("errors.data_dir_not_empty");
    case "data_dir_not_writable":
      return t("errors.data_dir_not_writable");
    case "data_dir_insufficient_space":
      return t("errors.data_dir_insufficient_space", {
        requiredBytes: params["requiredBytes"] ?? "?",
        availableBytes: params["availableBytes"] ?? "?",
      });
    case "data_dir_move_failed":
      return t("errors.data_dir_move_failed");
    case "data_dir_move_in_progress":
      return t("errors.data_dir_move_in_progress");
    case "data_dir_state_invalid":
      return t("errors.data_dir_state_invalid");
    case "social_link_unknown":
      return t("errors.social_link_unknown");
    case "browser_open_failed":
      return t("errors.browser_open_failed");
    case "logs_folder_open_failed":
      return t("errors.logs_folder_open_failed");
    case "internal":
      return t("errors.internal");
    default: {
      const unreachable: never = error.code;
      return unreachable;
    }
  }
}

/** Error thrown by every IPC wrapper; carries the stable `{ code, params }` from the core. */
export class LauncherError extends Error {
  readonly ipc: IpcError;

  constructor(ipc: IpcError) {
    super(ipc.code);
    this.name = "LauncherError";
    this.ipc = ipc;
  }
}

function isErrorCode(value: unknown): value is ErrorCode {
  return typeof value === "string" && (ERROR_CODES as readonly string[]).includes(value);
}

/** Normalize anything rejected by `invoke` into a LauncherError (unknown shapes → `internal`). */
export function toLauncherError(raw: unknown): LauncherError {
  if (raw instanceof LauncherError) {
    return raw;
  }
  if (typeof raw === "object" && raw !== null && "code" in raw && isErrorCode(raw.code)) {
    const params: Record<string, string> = {};
    if ("params" in raw && typeof raw.params === "object" && raw.params !== null) {
      for (const [key, value] of Object.entries(raw.params)) {
        if (typeof value === "string") {
          params[key] = value;
        }
      }
    }
    return new LauncherError({ code: raw.code, params });
  }
  return new LauncherError({ code: "internal", params: {} });
}
