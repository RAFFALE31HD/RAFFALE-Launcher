import { emit } from "@tauri-apps/api/event";
import { act, render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import { Modpacks } from "./Modpacks";
import { instance, mockModpacks, operation } from "./Modpacks.test-support";

it("binds overwrite decisions to the current proposal and offers repair after a failure", async () => {
  const calls = vi.fn();
  let current = instance({ status: "complete", generation: 7, installedVersion: "1" });
  const proposal = operation({
    state: "awaiting_confirmation", confirmation: { confirmationId: 11, affectedPaths: ["config/demo.toml"] },
  });
  mockModpacks(() => ({ instances: [current], retainedFolders: [] }), (command, args) => {
    calls(command, args);
    if (command === "modpack_update") return proposal;
    if (command === "modpack_confirm_overwrite") {
      const cancelled = operation({ state: "cancelled", snapshotRevision: 4 });
      current = { ...current, operation: cancelled };
      return cancelled;
    }
    if (command === "modpack_repair") return operation({ operationId: 4 });
    return null;
  });

  render(<Modpacks />);
  const user = userEvent.setup();
  expect(await screen.findByText("Mise à jour disponible")).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Mettre à jour le modpack" }));
  expect(calls).toHaveBeenCalledWith("modpack_update", {
    packId: "fabric", packVersion: "2", publicationRevision: 4,
  });
  const first = await screen.findByRole("alertdialog");
  expect(within(first).getByText("config/demo.toml")).toBeTruthy();

  const replacement = operation({ ...proposal, snapshotRevision: 3,
    confirmation: { confirmationId: 12, affectedPaths: ["config/new.toml"] },
  });
  await act(async () => {
    await emit("modpack-instance-changed", replacement);
    await emit("modpack-operation-progress", proposal);
  });
  const dialog = await screen.findByRole("alertdialog");
  expect(within(dialog).getByText("config/new.toml")).toBeTruthy();
  expect(within(dialog).queryByText("config/demo.toml")).toBeNull();
  await user.click(within(dialog).getByRole("button", { name: "Refuser le remplacement" }));
  expect(calls).toHaveBeenCalledWith("modpack_confirm_overwrite", {
    operationId: 3, confirmationId: 12, accept: false,
  });
  expect(await screen.findByText("Modpack installé · 1")).toBeTruthy();

  const failed = operation({ state: "failed", snapshotRevision: 5,
    issue: { code: "install_network_unavailable", params: {} },
  });
  current = { ...current, status: "incomplete", canRepair: true, operation: failed };
  await act(async () => { await emit("modpack-instance-changed", failed); });
  expect(await screen.findByText(/Vérifiez.*connexion/)).toBeTruthy();
  await user.click(await screen.findByRole("button", { name: "Réparer le modpack" }));
  expect(calls).toHaveBeenCalledWith("modpack_repair", { packId: "fabric" });
});
