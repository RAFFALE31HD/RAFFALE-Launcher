import { mockIPC } from "@tauri-apps/api/mocks";
import { render, screen } from "@testing-library/react";
import { expect, it } from "vitest";

import { Modpacks } from "./Modpacks";

it("retains the cached view and displays the specific update guidance", async () => {
  const view = { snapshotRevision: 2, publicationRevision: 1, freshness: "cached",
    refreshing: false, cards: [], issue: { code: "catalog_schema_unsupported", params: { direction: "newer" } } };
  mockIPC((command) => command === "catalog_get" || command === "catalog_refresh" ? view : null,
    { shouldMockEvents: true });
  render(<Modpacks />);
  expect(await screen.findByText("Mettez à jour le launcher")).toBeTruthy();
  expect(screen.getByText(/dernière version vérifiée/i)).toBeTruthy();
});

it("explains missing catalog configuration without a cached publication", async () => {
  const view = { snapshotRevision: 1, publicationRevision: null, freshness: "unavailable",
    refreshing: false, cards: [], issue: { code: "catalog_not_configured", params: {} } };
  mockIPC((command) => command === "catalog_get" || command === "catalog_refresh" ? view : null,
    { shouldMockEvents: true });
  render(<Modpacks />);
  expect(await screen.findByText(/catalogue n’est pas configuré/)).toBeTruthy();
  expect(screen.getByRole("button", { name: "Réessayer" })).toBeTruthy();
  expect(screen.queryByText(/dernière version vérifiée/i)).toBeNull();
});
