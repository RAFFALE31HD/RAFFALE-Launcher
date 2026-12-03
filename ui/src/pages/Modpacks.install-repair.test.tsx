import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import { Modpacks } from "./Modpacks";

it("repairs the pinned installation and offers cancellation while checking files", async () => {
  const repair = vi.fn();
  const cancel = vi.fn();
  const checking = {
    packId: "fabric", operationId: 1, snapshotRevision: 1, phase: "checking",
    state: "running", completedFiles: 0, totalFiles: null, completedBytes: 0,
    totalBytes: null, bytesPerSecond: 0, issue: null,
  };
  mockIPC((command, args) => {
    if (command === "catalog_get" || command === "catalog_refresh") {
      return {
        snapshotRevision: 1, publicationRevision: 4, freshness: "fresh", refreshing: false, issue: null,
        cards: [{ id: "fabric", name: "Fabric", description: "Pack RAFFALE", loader: "fabric",
          minecraftVersion: "1.21.1", currentVersion: "2", localState: "not_installed", hasCover: false }],
      };
    }
    if (command === "game_install_get") {
      return { packId: "fabric", packVersion: "2", readiness: "needs_repair", operation: null };
    }
    if (command === "game_install_repair") {
      repair(args);
      return { ...checking, operationId: repair.mock.calls.length };
    }
    if (command === "game_install_cancel") {
      cancel(args);
      return { ...checking, state: "cancelling", snapshotRevision: 2 };
    }
    return null;
  }, { shouldMockEvents: true });
  render(<Modpacks />);
  await userEvent.click(await screen.findByRole("button", { name: "Réparer les fichiers du jeu" }));
  expect(await screen.findByText("Vérification de l’installation…")).toBeTruthy();
  expect(screen.getByRole("button", { name: "Annuler l’installation" })).toBeTruthy();
  expect(repair).toHaveBeenCalledExactlyOnceWith({ packId: "fabric" });
  await userEvent.click(screen.getByRole("button", { name: "Annuler l’installation" }));
  expect(cancel).toHaveBeenCalledExactlyOnceWith({ operationId: 1 });
  await act(async () => {
    await emit("game-install-changed", { ...checking, state: "cancelled", snapshotRevision: 3 });
  });
  await userEvent.click(await screen.findByRole("button", { name: "Réparer les fichiers du jeu" }));
  expect(repair).toHaveBeenCalledTimes(2);
});
