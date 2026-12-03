import { mockIPC } from "@tauri-apps/api/mocks";
import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";

import { Modpacks } from "./Modpacks";

it("shows signed publication cards and replaces them on refresh", async () => {
  let refreshes = 0;
  const view = (revision: number, name: string) => ({
    snapshotRevision: revision, publicationRevision: revision, freshness: "fresh",
    refreshing: false, issue: null,
    cards: [{ id: name.toLowerCase(), name, description: "Pack RAFFALE.", loader: "fabric",
      minecraftVersion: "1.21", currentVersion: "1", localState: "not_installed", hasCover: true }],
  });
  mockIPC((command) => {
    if (command === "catalog_get") return view(1, "Ancien");
    if (command === "catalog_refresh") {
      refreshes += 1;
      return refreshes === 1 ? view(1, "Ancien") : view(2, "Nouveau");
    }
    if (command === "catalog_cover") return new ArrayBuffer(0);
    return null;
  }, { shouldMockEvents: true });
  render(<Modpacks />);
  await screen.findByRole("heading", { name: "Ancien" });
  expect(screen.getByText("Modpack non installé")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Actualiser" }));
  await screen.findByRole("heading", { name: "Nouveau" });
  expect(screen.queryByRole("heading", { name: "Ancien" })).toBeNull();
});

it("ignores a delayed list when a newer invalidation has been rendered", async () => {
  const { emit } = await import("@tauri-apps/api/event");
  const { act, waitFor } = await import("@testing-library/react");
  let reads = 0;
  let resolveOlder: ((value: unknown) => void) | undefined;
  const list = (revision: number, name: string) => ({
    snapshotRevision: revision, publicationRevision: revision, freshness: "fresh",
    refreshing: false, issue: null, cards: [{
      id: "fabric", name, description: "Pack RAFFALE.", loader: "fabric",
      minecraftVersion: "1.21", currentVersion: "1", localState: "not_installed", hasCover: false,
    }],
  });
  mockIPC((command) => {
    if (command === "catalog_refresh") return list(3, "Nouveau");
    if (command === "catalog_get") {
      reads += 1;
      if (reads === 1) return new Promise((resolve) => { resolveOlder = resolve; });
      return list(3, "Nouveau");
    }
    return null;
  }, { shouldMockEvents: true });
  render(<Modpacks />);
  await waitFor(() => expect(resolveOlder).toBeDefined());
  await act(async () => { await emit("catalog-changed", { snapshotRevision: 3 }); });
  await screen.findByRole("heading", { name: "Nouveau" });
  await act(async () => { resolveOlder?.(list(1, "Ancien")); });
  expect(screen.queryByRole("heading", { name: "Ancien" })).toBeNull();
});
