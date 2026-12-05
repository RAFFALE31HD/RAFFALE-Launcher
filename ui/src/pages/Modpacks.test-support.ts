import { mockIPC } from "@tauri-apps/api/mocks";

import type { CatalogView } from "../ipc/generated/CatalogView";
import type { ModpackInstances } from "../ipc/generated/ModpackInstances";
import type { ModpackInstanceView } from "../ipc/generated/ModpackInstanceView";
import type { ModpackProgress } from "../ipc/generated/ModpackProgress";

export const publication: CatalogView = {
  snapshotRevision: 1, publicationRevision: 4, freshness: "fresh", refreshing: false, issue: null,
  cards: [{ id: "fabric", name: "Fabric", description: "Pack RAFFALE", loader: "fabric",
    minecraftVersion: "1.21.1", currentVersion: "2", localState: "not_installed", hasCover: false }],
};

export const instance = (overrides: Partial<ModpackInstanceView> = {}): ModpackInstanceView => ({
  packId: "fabric", status: "absent", generation: null, installedVersion: null,
  advertisedVersion: "2", latestEligible: true, canResume: false, canRepair: false,
  canRemove: false, canOpen: false, operation: null, ...overrides,
});

export const operation = (overrides: Partial<ModpackProgress> = {}): ModpackProgress => ({
  packId: "fabric", operationId: 3, snapshotRevision: 1, phase: "acquiring", state: "running",
  completedFiles: 1, totalFiles: 4, completedBytes: 5, totalBytes: 20, bytesPerSecond: 2,
  confirmation: null, issue: null, ...overrides,
});

export function mockModpacks(
  instances: () => ModpackInstances,
  handler: Parameters<typeof mockIPC>[0],
  catalog = publication,
) {
  mockIPC((command, args) => {
    if (command === "catalog_get" || command === "catalog_refresh") return catalog;
    if (command === "modpack_instances_get") return instances();
    if (command === "game_install_get") return {
      packId: "fabric", packVersion: "2", readiness: "ready", operation: null,
    };
    return handler(command, args);
  }, { shouldMockEvents: true });
}
