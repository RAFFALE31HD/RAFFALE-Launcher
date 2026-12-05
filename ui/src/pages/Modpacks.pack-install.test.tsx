import { emit } from "@tauri-apps/api/event";
import { act, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import { Modpacks } from "./Modpacks";
import { instance, mockModpacks, operation } from "./Modpacks.test-support";

it("installs the exact published pack, cancels by operation, and resumes an incomplete pack", async () => {
  const calls = vi.fn();
  let current = instance();
  mockModpacks(() => ({ instances: [current], retainedFolders: [] }), (command, args) => {
    calls(command, args);
    if (command === "modpack_install") return operation();
    if (command === "modpack_cancel") return operation({ snapshotRevision: 2, state: "cancelling" });
    if (command === "modpack_resume") return operation({ operationId: 4 });
    return null;
  });

  render(<Modpacks />);
  const user = userEvent.setup();
  await screen.findByText("Jeu préparé");
  await user.click(await screen.findByRole("button", { name: "Installer le modpack" }));
  expect(calls).toHaveBeenCalledWith("modpack_install", {
    packId: "fabric", packVersion: "2", publicationRevision: 4,
  });
  expect(await screen.findByText("1 sur 4 fichiers")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Préparer le jeu" })).toBeNull();
  await user.click(screen.getByRole("button", { name: "Annuler l’opération" }));
  expect(calls).toHaveBeenCalledWith("modpack_cancel", { operationId: 3 });

  const cancelled = operation({ snapshotRevision: 3, state: "cancelled" });
  current = instance({ status: "incomplete", canResume: true, operation: cancelled });
  await act(async () => {
    await emit("modpack-instance-changed", cancelled);
    await emit("modpack-operation-progress", operation());
  });
  expect(await screen.findByText("Installation du modpack incomplète")).toBeTruthy();
  await user.click(await screen.findByRole("button", { name: "Reprendre l’installation du modpack" }));
  expect(calls).toHaveBeenCalledWith("modpack_resume", { packId: "fabric" });

  const completed = operation({ operationId: 4, snapshotRevision: 2, state: "succeeded" });
  current = instance({ status: "complete", generation: 1, installedVersion: "2", operation: completed });
  await act(async () => { await emit("modpack-instance-changed", completed); });
  expect(await screen.findByText("Modpack installé · 2")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Installer le modpack" })).toBeNull();
});
