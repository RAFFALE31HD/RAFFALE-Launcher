import { mockIPC } from "@tauri-apps/api/mocks";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";

import { Modpacks } from "./Modpacks";

it("updates a file choice after its durable reply", async () => {
  const publication = { snapshotRevision: 1, publicationRevision: 1, freshness: "fresh",
    refreshing: false, issue: null, cards: [{ id: "fabric", name: "Fabric",
      description: "Pack RAFFALE.", minecraftVersion: "1.21", loader: "fabric",
      currentVersion: "1", hasCover: false, localState: "up_to_date" }] };
  const options = (enabled: boolean) => ({ snapshotRevision: enabled ? 1 : 2,
    packId: "fabric", version: "1", publicationRevision: 1,
    items: [{ itemId: "item", displayPath: "shaderpacks/choice.zip", enabled }] });
  const calls: unknown[] = [];
  mockIPC((command, payload) => {
    if (command === "catalog_get" || command === "catalog_refresh") return publication;
    if (command === "catalog_pack_options") return options(true);
    if (command === "catalog_set_optional") {
      calls.push(payload);
      return options(false);
    }
    return null;
  }, { shouldMockEvents: true });
  render(<Modpacks />);
  await userEvent.click(await screen.findByRole("button", { name: "Options" }));
  await userEvent.click(await screen.findByRole("checkbox", { name: "shaderpacks/choice.zip" }));
  await waitFor(() => expect(screen.getByRole("checkbox", { name: "shaderpacks/choice.zip" })).toHaveProperty("checked", false));
  expect(calls).toEqual([{ packId: "fabric", publicationRevision: 1, itemId: "item", enabled: false }]);
});

it("keeps the previous choice when storage rejects the change", async () => {
  const publication = { snapshotRevision: 1, publicationRevision: 1, freshness: "fresh",
    refreshing: false, issue: null, cards: [{ id: "fabric", name: "Fabric",
      description: "Pack RAFFALE.", minecraftVersion: "1.21", loader: "fabric",
      currentVersion: "1", hasCover: false, localState: "up_to_date" }] };
  mockIPC((command) => {
    if (command === "catalog_get" || command === "catalog_refresh") return publication;
    if (command === "catalog_pack_options") return { snapshotRevision: 1,
      packId: "fabric", version: "1", publicationRevision: 1,
      items: [{ itemId: "item", displayPath: "shaderpacks/choice.zip", enabled: true }] };
    if (command === "catalog_set_optional") return Promise.reject({ code: "catalog_preferences_unavailable", params: {} });
    return null;
  }, { shouldMockEvents: true });
  render(<Modpacks />);
  await userEvent.click(await screen.findByRole("button", { name: "Options" }));
  await userEvent.click(await screen.findByRole("checkbox", { name: "shaderpacks/choice.zip" }));
  expect(await screen.findByRole("alert")).toBeTruthy();
  expect(screen.getByRole("checkbox", { name: "shaderpacks/choice.zip" })).toHaveProperty("checked", true);
});
