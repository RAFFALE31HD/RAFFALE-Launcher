import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import { Modpacks } from "./Modpacks";
import { instance } from "./Modpacks.test-support";
import type { ModpackProgress } from "../ipc/generated/ModpackProgress";

const publication = {
  snapshotRevision: 1, publicationRevision: 9, freshness: "fresh", refreshing: false, issue: null,
  cards: [{ id: "fabric", name: "Fabric", description: "Pack RAFFALE", loader: "fabric",
    minecraftVersion: "1.21.1", currentVersion: "2", localState: "not_installed", hasCover: false }],
};

const operation: ModpackProgress = {
  packId: "fabric", operationId: 1, snapshotRevision: 2, phase: "acquiring", state: "running",
  completedFiles: 2, totalFiles: 4, completedBytes: 300, totalBytes: 600, bytesPerSecond: 2_000_000,
  confirmation: null, issue: null,
};

it("keeps newer progress and shows localized throughput", async () => {
  mockIPC((command) => {
    if (command === "catalog_get" || command === "catalog_refresh") return publication;
    if (command === "modpack_instances_get") return { instances: [instance({ status: "incomplete", operation })], retainedFolders: [] };
    return null;
  }, { shouldMockEvents: true });
  render(<Modpacks />);
  await screen.findByText("2 sur 4 fichiers");
  expect(screen.getByText("2 Mo/s")).toBeTruthy();
  await act(async () => { await emit("modpack-operation-progress", { ...operation, snapshotRevision: 1, completedFiles: 1 }); });
  expect(screen.queryByText("1 sur 4 fichiers")).toBeNull();
  expect(screen.getByRole("progressbar").getAttribute("value")).toBe("300");
});

it.each([
  ["install_disk_full", "Libérez de l’espace"],
  ["install_data_unavailable", "Rétablissez l’accès en écriture"],
] as const)("shows specific recovery for %s", async (code, recovery) => {
  mockIPC((command) => {
    if (command === "catalog_get" || command === "catalog_refresh") return publication;
    if (command === "modpack_instances_get") {
      return { instances: [instance({ status: "incomplete", canResume: true,
        operation: { ...operation, state: "failed", issue: { code, params: {} } } })], retainedFolders: [] };
    }
    return null;
  }, { shouldMockEvents: true });
  render(<Modpacks />);
  expect(await screen.findByText(new RegExp(recovery))).toBeTruthy();
  expect(screen.getByRole("button", { name: "Reprendre l’installation du modpack" })).toBeTruthy();
});

it("shows game readiness after resume independently of the modpack status", async () => {
  const cancel = vi.fn();
  const resume = vi.fn();
  let snapshot = operation;
  let readiness = "incomplete";
  mockIPC((command, args) => {
    if (command === "catalog_get" || command === "catalog_refresh") return publication;
    if (command === "modpack_instances_get") return { instances: [instance({ status: "incomplete", canResume: true, operation: snapshot })], retainedFolders: [] };
    if (command === "game_install_get") return { packId: "fabric", packVersion: "2", readiness, operation: null };
    if (command === "modpack_cancel") {
      cancel(args);
      return { ...operation, state: "cancelling", snapshotRevision: 3 };
    }
    if (command === "modpack_resume") {
      resume(args);
      return { ...operation, operationId: 2, snapshotRevision: 1 };
    }
    return null;
  }, { shouldMockEvents: true });

  render(<Modpacks />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Annuler l’opération" }));
  expect(cancel).toHaveBeenCalledExactlyOnceWith({ operationId: 1 });
  snapshot = { ...operation, state: "cancelled", snapshotRevision: 4 };
  await act(async () => { await emit("modpack-instance-changed", snapshot); });
  await user.click(await screen.findByRole("button", { name: "Reprendre l’installation du modpack" }));
  expect(resume).toHaveBeenCalledExactlyOnceWith({ packId: "fabric" });
  expect(await screen.findByRole("button", { name: "Annuler l’opération" })).toBeTruthy();
  readiness = "ready";
  snapshot = { ...operation, operationId: 2, snapshotRevision: 2, state: "succeeded" };
  await act(async () => {
    await emit("modpack-instance-changed", snapshot);
    await emit("game-install-changed", snapshot);
  });
  expect(await screen.findByText("Jeu préparé")).toBeTruthy();
  expect(screen.getByText("Installation du modpack incomplète")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Vérifier les fichiers du jeu" })).toBeNull();
  expect(screen.queryByRole("button", { name: "Réparer les fichiers du jeu" })).toBeNull();
});
