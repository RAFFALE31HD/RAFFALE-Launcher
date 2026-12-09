import { emit } from "@tauri-apps/api/event";
import { act, fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import type { LaunchView } from "../ipc/generated/LaunchView";
import type { SessionSnapshot } from "../ipc/generated/SessionSnapshot";
import { Modpacks } from "./Modpacks";
import { instance, mockModpacks } from "./Modpacks.test-support";

export const installed = instance({ status: "complete", generation: 7, installedVersion: "1" });

export function launchView(root = "root-a", accountSelectionRevision = 12): LaunchView {
  const selection = { packId: "fabric", dataRootRevision: root, generation: 7 };
  return {
    packId: selection.packId,
    dataRootRevision: root,
    instanceSelector: selection,
    playSelector: { instance: selection, accountSelectionRevision },
    availability: { status: "available" },
    latestSession: null,
    memory: {
      instanceMaxMib: 3072, globalMaxMib: 2048, effectiveMaxMib: 3072,
      bounds: { totalMib: 8192, reserveMib: 2048, minMib: 1024, maxMib: 6144,
        stepMib: 512, defaultMib: 2048, belowRecommended: false },
    },
  };
}

export function session(overrides: Partial<SessionSnapshot> = {}): SessionSnapshot {
  return {
    packId: "fabric", dataRootRevision: "root-a", sessionId: "session-a", revision: 1,
    stage: "checking_installation", issue: null,
    diagnostics: { consoleAvailable: false, consoleTruncated: false, reportAvailable: false },
    ...overrides,
  };
}

export function deferred<T>() {
  let resolve!: (value: T) => void;
  const promise = new Promise<T>((accept) => { resolve = accept; });
  return { promise, resolve };
}

export function renderPack(handler: Parameters<typeof mockModpacks>[1]) {
  mockModpacks(() => ({ instances: [installed], retainedFolders: [] }), handler);
  return render(<Modpacks />);
}

const playButton = () => screen.findByRole("button", { name: "Jouer" });

it("forwards the installed selectors unchanged while a pack update is advertised", async () => {
  const calls = vi.fn();
  const view = launchView();
  renderPack((command, args) => {
    calls(command, args);
    if (command === "game_launch_get") return view;
    if (command === "game_launch_set_instance_memory") {
      view.memory = { ...view.memory!, instanceMaxMib: null, effectiveMaxMib: 2048 };
      return view.memory;
    }
    if (command === "game_launch_start") {
      view.latestSession = session();
      return view.latestSession;
    }
    return null;
  });
  const user = userEvent.setup();
  expect(await screen.findByText("Mise à jour disponible")).toBeTruthy();
  await user.click(await screen.findByRole("button", { name: "Utiliser le réglage global" }));
  expect(calls).toHaveBeenCalledWith("game_launch_set_instance_memory", {
    selection: view.instanceSelector, maxMemoryMib: null,
  });
  await waitFor(async () => expect((await playButton()).hasAttribute("disabled")).toBe(false));
  await user.click(await playButton());
  expect(calls).toHaveBeenCalledWith("game_launch_start", { selection: view.playSelector });
  expect(await screen.findByText("Vérification de l’installation…")).toBeTruthy();
  expect((await playButton()).hasAttribute("disabled")).toBe(true);
  expect(screen.queryByRole("button", { name: "Mettre à jour le modpack" })).toBeNull();
});

it("keeps Play disabled for a blocked account with French guidance", async () => {
  const view = launchView();
  view.playSelector = null;
  view.availability = { status: "blocked", issue: { code: "reauthentication_required", params: {} } };
  renderPack((command) => command === "game_launch_get" ? view : null);
  expect((await playButton()).hasAttribute("disabled")).toBe(true);
  expect((await screen.findByRole("alert")).textContent).toMatch(/reconnect/i);
});

it("adopts an unfamiliar session through a read before Play resolves and keeps its highest revision", async () => {
  const started = deferred<SessionSnapshot>();
  const view = launchView();
  renderPack((command) => {
    if (command === "game_launch_get") return { ...view };
    if (command === "game_launch_start") return started.promise;
    return null;
  });
  const user = userEvent.setup();
  await user.click(await playButton());
  const running = session({ stage: "running", revision: 4 });
  view.latestSession = session();
  await act(async () => { await emit("game-launch-changed", running); });
  expect(await screen.findByText("Partie en cours")).toBeTruthy();
  await act(async () => {
    started.resolve(session());
    await emit("game-launch-changed", session({ stage: "starting", revision: 3 }));
  });
  expect(screen.getByText("Partie en cours")).toBeTruthy();
});

it("discards superseded reads and ignores prior-root events and Play replies", async () => {
  const started = deferred<SessionSnapshot>();
  const staleRead = deferred<LaunchView>();
  let view: LaunchView | Promise<LaunchView> = launchView();
  const read = vi.fn(() => view);
  renderPack((command) => {
    if (command === "game_launch_get") return read();
    if (command === "game_launch_start") return started.promise;
    return null;
  });
  await userEvent.setup().click(await playButton());
  view = staleRead.promise;
  fireEvent(window, new Event("focus"));
  await waitFor(() => expect(read).toHaveBeenCalledTimes(2));
  view = launchView("root-b", 13);
  await act(async () => { await emit("accounts-changed"); });
  await act(async () => { staleRead.resolve(launchView()); });
  await waitFor(() => expect(read).toHaveBeenCalledTimes(3));
  await act(async () => {
    started.resolve(session({ stage: "running", revision: 4 }));
    await emit("game-launch-changed", session({ stage: "running", revision: 5 }));
  });
  expect(screen.queryByText("Partie en cours")).toBeNull();
  expect((await playButton()).hasAttribute("disabled")).toBe(false);
  expect(read).toHaveBeenCalledTimes(3);
});

it("re-reads for an unfamiliar console session and ignores console events from the previous root", async () => {
  const view = launchView();
  const read = vi.fn(() => ({ ...view }));
  renderPack((command) => command === "game_launch_get" ? read() : null);
  await waitFor(async () => expect((await playButton()).hasAttribute("disabled")).toBe(false));
  await act(async () => {
    await emit("game-launch-console-changed", {
      packId: "fabric", dataRootRevision: "other-root", sessionId: "wrong", latestSequence: 10,
    });
  });
  expect(read).toHaveBeenCalledTimes(1);

  view.latestSession = session({ stage: "crashed", revision: 5 });
  await act(async () => {
    await emit("game-launch-console-changed", {
      packId: "fabric", dataRootRevision: "root-a", sessionId: "session-a", latestSequence: 3,
    });
  });
  expect(await screen.findByText("Arrêt inattendu de Minecraft")).toBeTruthy();
  expect(read).toHaveBeenCalledTimes(2);
  expect(screen.queryByRole("button", { name: "Voir le rapport d’arrêt" })).toBeNull();
});
