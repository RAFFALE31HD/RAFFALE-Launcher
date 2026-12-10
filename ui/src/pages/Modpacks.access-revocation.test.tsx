import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import * as events from "../ipc/events";
import type { InstanceSelector } from "../ipc/generated/InstanceSelector";
import type { PackCard } from "../ipc/generated/PackCard";
import type { RestrictedCatalog } from "../ipc/generated/RestrictedCatalog";
import type { RestrictedInstalledStatus } from "../ipc/generated/RestrictedInstalledStatus";
import type { SessionSnapshot } from "../ipc/generated/SessionSnapshot";
import { Modpacks } from "./Modpacks";
import { mockModpacks, publication } from "./Modpacks.test-support";

const receipt: InstanceSelector = { packId: "private-pack", dataRootRevision: "private-root", generation: 7 };
const card: PackCard = {
  ...publication.cards[0]!,
  id: receipt.packId,
  name: "Owner pack",
  description: "Members-only details",
  localState: "update_available",
  hasCover: true,
};
const worlds = "Ouvrir le dossier des mondes";
type MockHandler = Parameters<typeof mockModpacks>[1];
const oldSession: SessionSnapshot = {
  packId: receipt.packId, dataRootRevision: receipt.dataRootRevision, sessionId: "old-play",
  revision: 1, stage: "running", issue: null,
  diagnostics: { consoleAvailable: false, consoleTruncated: false, reportAvailable: false },
};

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((accept, decline) => { resolve = accept; reject = decline; });
  return { promise, resolve, reject };
}

function projection(selectionRevision: number, installedStatus: RestrictedInstalledStatus, revision: number, advertised = installedStatus === "eligible"): RestrictedCatalog {
  const entry = { card, installed: receipt, installedStatus, advertised };
  return { selectionRevision, revision, cards: [entry] };
}

function renderPacks(handler: MockHandler) {
  mockModpacks(() => ({ instances: [], retainedFolders: [] }), handler);
  return render(<Modpacks />);
}

it.each([
  ["revoked", "Votre accès à ce modpack a été révoqué."],
  ["unavailable", "La vérification de l’accès à ce modpack est temporairement indisponible."],
] as const)("shows owner-only worlds recovery when access is %s", async (status, guidance) => {
  let view = projection(3, "eligible", 1);
  const calls = vi.fn<MockHandler>();
  renderPacks((command, args) => {
    calls(command, args);
    if (command === "restricted_catalog_get" || command === "restricted_catalog_refresh") return view;
    if (command === "restricted_catalog_cover") return Uint8Array.of(1, 2, 3).buffer;
    return null;
  });
  const user = userEvent.setup();
  const owner = within(await screen.findByRole("article", { name: card.name }));
  expect(owner.getByRole("button", { name: "Jouer" })).toBeTruthy();
  expect(owner.getByRole("button", { name: "Mettre à jour le modpack" })).toBeTruthy();
  await owner.findByAltText("");
  calls.mockClear();

  view = projection(3, status, 2);
  await user.click(screen.getByRole("button", { name: "Actualiser" }));
  expect(await owner.findByText(guidance, { exact: false })).toBeTruthy();
  expect(owner.queryByText(card.description)).toBeNull();
  expect(owner.queryByAltText("")).toBeNull();
  expect(owner.queryByRole("button", { name: "Jouer" })).toBeNull();
  expect(owner.queryByRole("button", { name: "Mettre à jour le modpack" })).toBeNull();
  expect(owner.queryByRole("button", { name: "Installer le modpack" })).toBeNull();
  expect(calls.mock.calls.some(([command]) => command === "restricted_catalog_cover")).toBe(false);
  expect(screen.getByRole("article", { name: "Fabric" })).toBeTruthy();

  await user.click(owner.getByRole("button", { name: worlds }));
  expect(calls).toHaveBeenLastCalledWith("restricted_worlds", { selectionRevision: 3, instance: receipt });
  expect(owner.queryByText(receipt.dataRootRevision)).toBeNull();

  view = projection(3, "eligible", 3);
  await user.click(owner.getByRole("button", { name: "Revérifier l’accès" }));
  expect(await owner.findByRole("button", { name: "Jouer" })).toBeTruthy();
  expect(owner.queryByText(guidance, { exact: false })).toBeNull();
});

it("allows Play for an eligible retained receipt while hiding discovery and update controls", async () => {
  const calls = vi.fn<MockHandler>();
  renderPacks((command, args) => {
    calls(command, args);
    if (command === "restricted_catalog_get" || command === "restricted_catalog_refresh") {
      return projection(3, "eligible", 1, false);
    }
    if (command === "restricted_play") return oldSession;
    return null;
  });
  const owner = within(await screen.findByRole("article", { name: card.name }));
  expect(owner.queryByText(card.description)).toBeNull();
  expect(owner.queryByRole("button", { name: "Mettre à jour le modpack" })).toBeNull();
  expect(calls.mock.calls.some(([command]) => command === "restricted_catalog_cover")).toBe(false);
  expect(owner.getByRole("button", { name: worlds })).toBeTruthy();
  await userEvent.setup().click(owner.getByRole("button", { name: "Jouer" }));
  expect(calls).toHaveBeenLastCalledWith("restricted_play", { selectionRevision: 3, instance: receipt });
});

it("discards an in-flight Play reply when the same installed receipt becomes recovery-only", async () => {
  let view = projection(3, "eligible", 1);
  const play = deferred<SessionSnapshot>();
  renderPacks((command) => {
    if (command === "restricted_catalog_get" || command === "restricted_catalog_refresh") return view;
    if (command === "restricted_play") return play.promise;
    return null;
  });
  const user = userEvent.setup();
  const owner = within(await screen.findByRole("article", { name: card.name }));
  await user.click(owner.getByRole("button", { name: "Jouer" }));
  expect(owner.getByText("Demande de lancement…")).toBeTruthy();

  view = projection(3, "revoked", 2);
  await user.click(screen.getByRole("button", { name: "Actualiser" }));
  await waitFor(() => expect(owner.getByRole("button", { name: worlds }).hasAttribute("disabled")).toBe(false));
  await act(async () => play.resolve(oldSession));
  expect(owner.queryByText("Partie en cours")).toBeNull();
  expect(owner.queryByText("Demande de lancement…")).toBeNull();
});

it("reads game state after subscribing, accepts only matching events, and keeps the highest session revision", async () => {
  const play = deferred<SessionSnapshot>();
  const olderRead = deferred<SessionSnapshot>();
  const listenerReady = deferred<undefined>();
  const calls = vi.fn<MockHandler>();
  let read: () => SessionSnapshot | Promise<SessionSnapshot> | null = () => null;
  const listen = events.onRestrictedGameChanged;
  const subscribe = vi.spyOn(events, "onRestrictedGameChanged").mockImplementation(async (handler) => {
    const stop = await listen(handler);
    await listenerReady.promise;
    return stop;
  });
  renderPacks((command, args) => {
    calls(command, args);
    if (command === "restricted_catalog_get" || command === "restricted_catalog_refresh") {
      return projection(3, "eligible", 1, false);
    }
    if (command === "restricted_game_get") return read();
    if (command === "restricted_play") return play.promise;
    return null;
  });
  const user = userEvent.setup();
  const owner = within(await screen.findByRole("article", { name: card.name }));
  const gameReads = () => calls.mock.calls.filter(([command]) => command === "restricted_game_get");
  expect(subscribe).toHaveBeenCalledOnce();
  expect(gameReads()).toHaveLength(0);
  await act(async () => listenerReady.resolve(undefined));
  subscribe.mockRestore();
  await waitFor(() => expect(gameReads()).toEqual([["restricted_game_get", { selectionRevision: 3, instance: receipt }]]));
  await user.click(owner.getByRole("button", { name: "Jouer" }));

  await act(async () => { await emit("restricted-game-changed", 2); });
  expect(gameReads()).toHaveLength(1);
  read = () => olderRead.promise;
  await act(async () => { await emit("restricted-game-changed", 3); });
  expect(gameReads()).toHaveLength(2);

  read = () => ({ ...oldSession, revision: 4, stage: "exited_normally" });
  await act(async () => { await emit("restricted-game-changed", 3); });
  expect(await owner.findByText("Partie terminée")).toBeTruthy();
  await act(async () => {
    play.resolve(oldSession);
    olderRead.resolve({ ...oldSession, revision: 2 });
  });
  expect(owner.getByText("Partie terminée")).toBeTruthy();
  expect(owner.queryByText("Partie en cours")).toBeNull();
  expect(owner.getByRole("button", { name: "Jouer" }).hasAttribute("disabled")).toBe(false);
});

it("clears recovery on account change and fences old catalog and worlds replies across A → B → A", async () => {
  let view: RestrictedCatalog | null = projection(3, "revoked", 2);
  let refresh: () => RestrictedCatalog | Promise<RestrictedCatalog> | null = () => view;
  const late = deferred<RestrictedCatalog>();
  const open = deferred<null>();
  const calls = vi.fn<MockHandler>();
  renderPacks((command, args) => {
    calls(command, args);
    if (command === "restricted_catalog_get") return view;
    if (command === "restricted_catalog_refresh") return refresh();
    if (command === "restricted_worlds" && view?.selectionRevision === 3) return open.promise;
    return null;
  });
  const user = userEvent.setup();
  const original = within(await screen.findByRole("article", { name: card.name }));
  await user.click(original.getByRole("button", { name: worlds }));
  expect(calls).toHaveBeenCalledWith("restricted_worlds", { selectionRevision: 3, instance: receipt });

  calls.mockClear();
  refresh = () => late.promise;
  await user.click(screen.getByRole("button", { name: "Actualiser" }));
  await waitFor(() => expect(calls).toHaveBeenCalledWith("restricted_catalog_refresh", {}));

  view = null;
  refresh = () => view;
  await act(async () => { await emit("accounts-changed"); });
  expect(screen.queryByRole("article", { name: card.name })).toBeNull();
  expect(screen.queryByRole("button", { name: worlds })).toBeNull();

  view = projection(5, "unavailable", 1);
  await act(async () => { await emit("accounts-changed"); });
  const returned = within(await screen.findByRole("article", { name: card.name }));
  await act(async () => {
    late.resolve(projection(3, "eligible", 100));
    open.reject({ code: "access_resource_unavailable", params: {} });
    await emit("game-launch-changed", oldSession);
  });
  expect(returned.queryByRole("alert")).toBeNull();
  expect(returned.queryByText("Partie en cours")).toBeNull();
  expect(returned.queryByRole("button", { name: "Jouer" })).toBeNull();
  await user.click(returned.getByRole("button", { name: worlds }));
  expect(calls).toHaveBeenLastCalledWith("restricted_worlds", { selectionRevision: 5, instance: receipt });
});
