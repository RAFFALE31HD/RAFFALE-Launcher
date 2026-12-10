import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import type { InstanceSelector } from "../ipc/generated/InstanceSelector";
import type { PackCard } from "../ipc/generated/PackCard";
import type { RestrictedCatalog } from "../ipc/generated/RestrictedCatalog";
import type { SessionSnapshot } from "../ipc/generated/SessionSnapshot";
import { Modpacks } from "./Modpacks";
import { mockModpacks, publication } from "./Modpacks.test-support";

const card: PackCard = {
  ...publication.cards[0]!, id: "private-pack", name: "Group pack",
  description: "Group-only description", hasCover: true,
};
const instance: InstanceSelector = { packId: card.id, dataRootRevision: "root-a", generation: 7 };
const catalog = (selectionRevision: number, installed: InstanceSelector | null = null): RestrictedCatalog => ({
  selectionRevision, revision: 1, cards: [{ card, installed, advertised: true, installedStatus: installed ? "eligible" : null }],
});
const emptyLocal = () => ({ instances: [], retainedFolders: [] });
const cover = () => Uint8Array.of(1, 2, 3).buffer;
type MockHandler = Parameters<typeof mockModpacks>[1];
const running: SessionSnapshot = {
  packId: card.id, dataRootRevision: instance.dataRootRevision, sessionId: "private-session", revision: 1,
  stage: "running", issue: null,
  diagnostics: { consoleAvailable: false, consoleTruncated: false, reportAvailable: false },
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((accept) => { resolve = accept; });
  return { promise, resolve };
}

it("shows restricted details and covers only for the eligible account and uses scoped selectors", async () => {
  let account: "guest" | "nonmember" | "member" = "guest";
  let installed: InstanceSelector | null = null;
  const calls = vi.fn<MockHandler>();
  mockModpacks(emptyLocal, (command, args) => {
    calls(command, args);
    if (command === "restricted_catalog_get" || command === "restricted_catalog_refresh") {
      return account === "member" ? catalog(3, installed) : null;
    }
    if (command === "restricted_catalog_cover") return cover();
    if (command === "restricted_install") installed = instance;
    if (command === "restricted_play") return running;
    return null;
  });
  const user = userEvent.setup();
  render(<Modpacks />);

  await screen.findByRole("article", { name: "Fabric" });
  await waitFor(() => expect(calls).toHaveBeenCalledWith("restricted_catalog_refresh", {}));
  expect(screen.queryByText(card.description)).toBeNull();
  expect(screen.queryByText("Fichiers personnels conservés")).toBeNull();
  expect(calls.mock.calls.some(([command]) => command === "restricted_catalog_cover")).toBe(false);

  account = "nonmember";
  await act(async () => { await emit("accounts-changed"); });
  expect(screen.queryByRole("article", { name: card.name })).toBeNull();

  account = "member";
  await act(async () => { await emit("accounts-changed"); });
  const restricted = within(await screen.findByRole("article", { name: card.name }));
  expect(restricted.getByText(card.description)).toBeTruthy();
  expect((await restricted.findByAltText("")).getAttribute("src")).toBe("data:image/png;base64,AQID");
  expect(calls).toHaveBeenCalledWith("restricted_catalog_cover", { selectionRevision: 3, packId: card.id, revision: 1 });
  await user.click(restricted.getByRole("button", { name: "Installer le modpack" }));
  expect(calls).toHaveBeenCalledWith("restricted_install", { selectionRevision: 3, packId: card.id, revision: 1, compatibility: "native" });

  const installedCard = within(await screen.findByRole("article", { name: card.name }));
  await user.click(await installedCard.findByRole("button", { name: "Ouvrir le dossier des mondes" }));
  await user.click(installedCard.getByRole("button", { name: "Jouer" }));
  expect(calls).toHaveBeenCalledWith("restricted_worlds", { selectionRevision: 3, instance });
  expect(calls).toHaveBeenCalledWith("restricted_play", { selectionRevision: 3, instance });
  expect(calls.mock.calls.some(([command, args]) => command === "modpack_open_folder"
    || (/^(catalog_cover|game_launch_get|modpack_install)$/.test(command) && args !== undefined
      && "packId" in args && args.packId === card.id))).toBe(false);
  expect(installedCard.queryByRole("button", { name: "Ouvrir le dossier du modpack" })).toBeNull();
  expect(screen.queryByText(instance.dataRootRevision)).toBeNull();
  expect(await installedCard.findByText("Partie en cours")).toBeTruthy();
});

it("clears scoped cards immediately and discards old catalog, cover, and control replies", async () => {
  const lateCatalog = deferred<RestrictedCatalog>();
  const lateCover = deferred<ArrayBuffer>();
  const latePlay = deferred<SessionSnapshot>();
  let account: "original" | "guest" | "returning" = "original";
  let refreshes = 0;
  const calls = vi.fn<MockHandler>();
  const returnedView = catalog(6, instance);
  returnedView.cards[0]!.card = { ...card, hasCover: false };
  mockModpacks(emptyLocal, (command, args) => {
    calls(command, args);
    if (command === "restricted_catalog_get") {
      if (account === "original") return catalog(4, instance);
      return account === "returning" ? returnedView : null;
    }
    if (command === "restricted_catalog_refresh") {
      refreshes += 1;
      if (account === "guest") return null;
      if (account === "returning") return returnedView;
      return refreshes === 1 ? catalog(4, instance) : lateCatalog.promise;
    }
    if (command === "restricted_catalog_cover") return lateCover.promise;
    if (command === "restricted_play") return account === "original" ? latePlay.promise : running;
    return null;
  });
  const user = userEvent.setup();
  render(<Modpacks />);
  const original = within(await screen.findByRole("article", { name: card.name }));
  await waitFor(() => expect(refreshes).toBe(1));
  await user.click(original.getByRole("button", { name: "Jouer" }));
  await user.click(screen.getByRole("button", { name: "Actualiser" }));
  await waitFor(() => expect(refreshes).toBe(2));

  account = "guest";
  await act(async () => { await emit("accounts-changed"); });
  expect(screen.queryByRole("article", { name: card.name })).toBeNull();
  expect(screen.getByRole("article", { name: "Fabric" })).toBeTruthy();

  account = "returning";
  await act(async () => { await emit("accounts-changed"); });
  const returned = within(await screen.findByRole("article", { name: card.name }));
  await act(async () => {
    lateCatalog.resolve(catalog(4, instance));
    lateCover.resolve(cover());
    latePlay.resolve(running);
  });
  expect(screen.queryByAltText("")).toBeNull();
  expect(returned.queryByText("Partie en cours")).toBeNull();
  expect(returned.getByRole("button", { name: "Jouer" }).hasAttribute("disabled")).toBe(false);
  await user.click(returned.getByRole("button", { name: "Jouer" }));
  expect(calls).toHaveBeenLastCalledWith("restricted_play", { selectionRevision: 6, instance });
});

it("keeps public retained folders available when restricted access becomes unavailable", async () => {
  let unavailable = false;
  const calls = vi.fn<MockHandler>();
  mockModpacks(() => ({
    instances: [], retainedFolders: [{ packId: "fabric", retainedId: "public-retained" }],
  }), (command, args) => {
    calls(command, args);
    if (command === "restricted_catalog_get" || command === "restricted_catalog_refresh") {
      if (unavailable) throw { code: "access_service_unavailable", params: {} };
      return catalog(3, instance);
    }
    if (command === "restricted_worlds") {
      throw { code: "access_resource_unavailable", params: {} };
    }
    return null;
  });
  const user = userEvent.setup();
  render(<Modpacks />);
  const restricted = within(await screen.findByRole("article", { name: card.name }));
  await user.click(restricted.getByRole("button", { name: "Ouvrir le dossier des mondes" }));
  expect((await restricted.findByRole("alert")).textContent).toContain("indisponible pour votre compte");

  unavailable = true;
  await user.click(screen.getByRole("button", { name: "Actualiser" }));
  expect((await screen.findByRole("alert")).textContent).toContain("service d’accès est temporairement indisponible");
  expect(screen.queryByRole("article", { name: card.name })).toBeNull();
  expect(screen.getByRole("article", { name: "Fabric" })).toBeTruthy();
  await user.click(screen.getByRole("button", { name: "Ouvrir les fichiers conservés de fabric" }));
  expect(calls).toHaveBeenLastCalledWith("modpack_open_folder", { retainedId: "public-retained" });
});
