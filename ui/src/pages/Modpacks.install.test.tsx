import { mockIPC } from "@tauri-apps/api/mocks";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import { Modpacks } from "./Modpacks";

it("starts game preparation for the exact published pack version", async () => {
  const start = vi.fn();
  const publication = {
    snapshotRevision: 1, publicationRevision: 4, freshness: "fresh", refreshing: false,
    issue: null, cards: [{ id: "fabric", name: "Fabric", description: "Pack RAFFALE", loader: "fabric",
      minecraftVersion: "1.21.1", currentVersion: "2", localState: "not_installed", hasCover: false }],
  };
  mockIPC((command, args) => {
    if (command === "catalog_get" || command === "catalog_refresh") return publication;
    if (command === "game_install_get") return { packId: "fabric", packVersion: null, readiness: "absent", operation: null };
    if (command === "game_install_start") {
      start(args);
      return { packId: "fabric", operationId: 1, snapshotRevision: 1, phase: "resolving",
        state: "running", completedFiles: 0, totalFiles: null, completedBytes: 0,
        totalBytes: null, bytesPerSecond: 0, issue: null };
    }
    return null;
  }, { shouldMockEvents: true });

  render(<Modpacks />);
  await userEvent.click(await screen.findByRole("button", { name: "Préparer le jeu" }));
  await screen.findByRole("button", { name: "Annuler l’installation" });
  expect(start).toHaveBeenCalledExactlyOnceWith({ packId: "fabric", packVersion: "2", publicationRevision: 4 });
});

it("requires player confirmation for the fallback advertised by the core", async () => {
  const start = vi.fn();
  mockIPC((command, args) => {
    if (command === "catalog_get" || command === "catalog_refresh") {
      return {
        snapshotRevision: 1, publicationRevision: 4, freshness: "fresh", refreshing: false,
        issue: null, cards: [{ id: "fabric", name: "Fabric", description: "Pack RAFFALE", loader: "fabric",
          minecraftVersion: "1.21.1", currentVersion: "2", localState: "not_installed", hasCover: false }],
      };
    }
    if (command === "game_install_get") return { packId: "fabric", packVersion: null, readiness: "absent", operation: null };
    if (command === "game_install_start") {
      start(args);
      return { packId: "fabric", operationId: 1, snapshotRevision: 1, phase: "resolving",
        state: "failed", completedFiles: 0, totalFiles: null, completedBytes: 0,
        totalBytes: null, bytesPerSecond: 0,
        issue: { code: "install_java_unavailable", params: { compatibilityMode: "x64_emulation" } } };
    }
    return null;
  }, { shouldMockEvents: true });

  render(<Modpacks />);
  const user = userEvent.setup();
  expect(screen.queryByRole("button", { name: "Utiliser le mode x64" })).toBeNull();
  await user.click(await screen.findByRole("button", { name: "Préparer le jeu" }));
  await user.click(await screen.findByRole("button", { name: "Utiliser le mode x64" }));
  expect(screen.getByRole("alertdialog")).toBeTruthy();
  expect(start).toHaveBeenCalledTimes(1);
  await user.click(screen.getByRole("button", { name: "Continuer en x64" }));
  expect(start).toHaveBeenLastCalledWith({
    packId: "fabric", packVersion: "2", publicationRevision: 4, compatibilityMode: "x64_emulation",
  });
});
