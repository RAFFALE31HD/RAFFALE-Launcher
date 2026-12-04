import { render, screen, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import { Modpacks } from "./Modpacks";
import { instance, mockModpacks, operation, publication } from "./Modpacks.test-support";

it("applies installed options using the current generation and shows effective and pending choices", async () => {
  const calls = vi.fn();
  const installed = instance({ status: "complete", generation: 7, installedVersion: "1" });
  mockModpacks(() => ({ instances: [installed], retainedFolders: [] }), (command, args) => {
    calls(command, args);
    if (command === "modpack_instance_options") return { packId: "fabric", generation: 7, items: [
      { optionId: "a", displayPath: "mods/a.jar", enabled: true, pendingEnabled: false },
    ] };
    if (command === "modpack_set_optional") return operation();
    return null;
  });

  render(<Modpacks />);
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Options installées" }));
  const choice = await screen.findByRole("checkbox", { name: /mods\/a.jar/ });
  expect(choice).toHaveProperty("checked", true);
  expect(screen.getByText("Désactivation en attente")).toBeTruthy();
  await user.click(choice);
  expect(calls).toHaveBeenCalledWith("modpack_set_optional", {
    packId: "fabric", generation: 7, optionId: "a", enabled: false,
  });
  expect(choice).toHaveProperty("checked", true);
});

it("confirms recoverable removal and opens withdrawn and retained folders by identity", async () => {
  const calls = vi.fn();
  let removed = false;
  const recovery = { packId: "fabric", retainedId: "saved-fabric" };
  mockModpacks(() => removed
    ? { instances: [], retainedFolders: [recovery] }
    : { instances: [instance({ status: "removing", generation: 7, installedVersion: "1",
      advertisedVersion: null, latestEligible: false, canOpen: true, canRemove: true })], retainedFolders: [] },
  (command, args) => {
    calls(command, args);
    if (command === "modpack_delete") {
      removed = true;
      return recovery;
    }
    return null;
  }, { ...publication, cards: [] });

  render(<Modpacks />);
  const user = userEvent.setup();
  const withdrawn = await screen.findByRole("article", { name: "fabric" });
  await user.click(within(withdrawn).getByRole("button", { name: "Ouvrir le dossier du modpack" }));
  expect(calls).toHaveBeenCalledWith("modpack_open_folder", { packId: "fabric" });
  await user.click(within(withdrawn).getByRole("button", { name: "Reprendre la suppression" }));
  await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Garder le modpack" }));
  expect(calls).not.toHaveBeenCalledWith("modpack_delete", expect.anything());
  await user.click(within(withdrawn).getByRole("button", { name: "Reprendre la suppression" }));
  await user.click(within(screen.getByRole("alertdialog")).getByRole("button", { name: "Supprimer le modpack" }));
  expect(calls).toHaveBeenCalledWith("modpack_delete", { packId: "fabric", expectedGeneration: 7 });
  await user.click(await screen.findByRole("button", { name: "Ouvrir les fichiers conservés de fabric" }));
  expect(calls).toHaveBeenCalledWith("modpack_open_folder", { retainedId: "saved-fabric" });
});
