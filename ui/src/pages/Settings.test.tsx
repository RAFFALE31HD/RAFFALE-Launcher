import { emit } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import type { DataDirCandidate } from "../ipc/generated/DataDirCandidate";
import type { SettingsView } from "../ipc/generated/SettingsView";
import { Settings } from "./Settings";

const VIEW: SettingsView = {
  dataDir: "~/.local/share/fr.raffale.launcher",
  dataDirIsDefault: true,
  dataDirState: "ready",
  maxMemoryMib: 2048,
  gameWindowBehavior: "keep_visible",
  memory: {
    totalMib: 8192,
    reserveMib: 2048,
    maxMib: 6144,
    minMib: 1024,
    stepMib: 512,
    defaultMib: 2048,
    belowRecommended: false,
  },
};

const CANDIDATE: DataDirCandidate = {
  path: "/mnt/games/raffale",
  contentBytes: 5 * 1024 * 1024,
  availableBytes: 100 * 1024 ** 3,
};

type Handler = (payload: unknown) => unknown;

function arg(payload: unknown, key: string): unknown {
  if (typeof payload !== "object" || payload === null) {
    return undefined;
  }
  return Object.entries(payload).find(([name]) => name === key)?.[1];
}

function backend(overrides: Record<string, Handler> = {}) {
  const calls: { cmd: string; payload: unknown }[] = [];
  const handlers: Record<string, Handler> = {
    settings_get: () => VIEW,
    app_info: () => ({ version: "0.1.0" }),
    settings_set_max_memory: (p) => ({ ...VIEW, maxMemoryMib: arg(p, "mib") }),
    data_dir_pick: () => CANDIDATE,
    data_dir_move: () => ({ ...VIEW, dataDir: CANDIDATE.path, dataDirIsDefault: false }),
    data_dir_adopt: () => ({ ...VIEW, dataDirState: "ready" }),
    logs_open_folder: () => null,
    ...overrides,
  };
  mockIPC(
    (cmd, payload) => {
      calls.push({ cmd, payload });
      const handler = handlers[cmd];
      return handler === undefined ? null : handler(payload);
    },
    { shouldMockEvents: true },
  );
  return calls;
}

describe("Settings page", () => {
  it("shows the memory control bounded by the machine and the version", async () => {
    backend();
    render(<Settings />);
    const slider = await screen.findByRole("slider", { name: "Mémoire maximale" });
    expect(slider.getAttribute("min")).toBe("1024");
    expect(slider.getAttribute("max")).toBe("6144");
    expect(slider.getAttribute("step")).toBe("512");
    expect(slider).toBeInstanceOf(HTMLInputElement);
    expect(slider instanceof HTMLInputElement ? slider.value : null).toBe("2048");
    expect(screen.getByText("2 Go")).toBeTruthy();
    expect(await screen.findByText("Version 0.1.0")).toBeTruthy();
    expect(screen.queryByText(/en dessous de la configuration recommandée/)).toBeNull();
  });

  it("warns when the machine is below the recommended memory", async () => {
    backend({
      settings_get: () => ({ ...VIEW, memory: { ...VIEW.memory, totalMib: 3072, belowRecommended: true } }),
    });
    render(<Settings />);
    expect(await screen.findByText(/en dessous de la configuration recommandée/)).toBeTruthy();
  });

  it("saves a new memory value", async () => {
    const calls = backend();
    render(<Settings />);
    const slider = await screen.findByRole("slider", { name: "Mémoire maximale" });
    fireEvent.change(slider, { target: { value: "4096" } });
    expect(screen.getByText("4 Go")).toBeTruthy();
    await waitFor(() =>
      expect(calls.filter((c) => c.cmd === "settings_set_max_memory").map((c) => c.payload)).toEqual([
        { mib: 4096 },
      ]),
    );
  });

  it("moves the data directory after confirmation, with progress", async () => {
    const user = userEvent.setup();
    let finish: (() => void) | undefined;
    const calls = backend({
      data_dir_move: () =>
        new Promise((resolve) => {
          finish = () => resolve({ ...VIEW, dataDir: CANDIDATE.path, dataDirIsDefault: false });
        }),
    });
    render(<Settings />);
    await user.click(await screen.findByRole("button", { name: "Changer de dossier…" }));
    const dialog = await screen.findByRole("alertdialog", { name: "Déplacer vos données ?" });
    expect(dialog.textContent).toContain(CANDIDATE.path);
    expect(dialog.textContent).toContain("5 Mo");
    expect(calls.some((c) => c.cmd === "data_dir_move")).toBe(false);

    await user.click(screen.getByRole("button", { name: "Déplacer" }));
    await waitFor(() => expect(calls.some((c) => c.cmd === "data_dir_move")).toBe(true));
    expect(calls.find((c) => c.cmd === "data_dir_move")?.payload).toEqual({ to: CANDIDATE.path });

    await emit("data-dir-move-progress", {
      phase: "copying",
      doneBytes: 2 * 1024 * 1024,
      totalBytes: 4 * 1024 * 1024,
      doneFiles: 1,
      totalFiles: 2,
    });
    const bar = await screen.findByRole("progressbar", { name: "Copie des fichiers" });
    expect(bar.getAttribute("value")).toBe("50");

    finish?.();
    expect(await screen.findByText("Dossier de données déplacé.")).toBeTruthy();
    expect(screen.getByText(CANDIDATE.path)).toBeTruthy();
  });

  it("does nothing when the folder picker is cancelled", async () => {
    const user = userEvent.setup();
    const calls = backend({ data_dir_pick: () => null });
    render(<Settings />);
    await user.click(await screen.findByRole("button", { name: "Changer de dossier…" }));
    await waitFor(() => expect(calls.some((c) => c.cmd === "data_dir_pick")).toBe(true));
    expect(screen.queryByRole("alertdialog")).toBeNull();
  });

  it.each([
    ["data_dir_not_empty", "contient déjà des fichiers"],
    ["data_dir_nested", "ne peut pas se trouver dans le dossier actuel"],
    ["data_dir_not_writable", "ne peut pas écrire dans ce dossier"],
  ])("explains the %s refusal with its code", async (code, text) => {
    const user = userEvent.setup();
    backend({
      data_dir_pick: () => {
        throw { code, params: {} };
      },
    });
    render(<Settings />);
    await user.click(await screen.findByRole("button", { name: "Changer de dossier…" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain(text);
    expect(alert.textContent).toContain(`Code : ${code}`);
  });

  it("offers to choose another folder or the default one when the directory is unavailable", async () => {
    const user = userEvent.setup();
    const calls = backend({
      settings_get: () => ({ ...VIEW, dataDirIsDefault: false, dataDirState: "unavailable" }),
    });
    render(<Settings />);
    expect(await screen.findByText(/introuvable ou inaccessible/)).toBeTruthy();
    expect(screen.queryByRole("button", { name: "Changer de dossier…" })).toBeNull();
    expect(screen.getByRole("button", { name: "Choisir un autre dossier" })).toBeTruthy();

    await user.click(screen.getByRole("button", { name: "Utiliser le dossier par défaut" }));
    await waitFor(() =>
      expect(calls.find((c) => c.cmd === "data_dir_adopt")?.payload).toEqual({ to: null }),
    );
    expect(await screen.findByText("Nouvel emplacement enregistré.")).toBeTruthy();
  });

  it("adopts a picked folder without moving anything while unavailable", async () => {
    const user = userEvent.setup();
    const calls = backend({
      settings_get: () => ({ ...VIEW, dataDirIsDefault: false, dataDirState: "unavailable" }),
    });
    render(<Settings />);
    await user.click(await screen.findByRole("button", { name: "Choisir un autre dossier" }));
    await waitFor(() =>
      expect(calls.find((c) => c.cmd === "data_dir_adopt")?.payload).toEqual({ to: CANDIDATE.path }),
    );
    expect(calls.some((c) => c.cmd === "data_dir_move")).toBe(false);
  });
});

describe("Settings logs action", () => {
  it("opens the logs folder", async () => {
    const user = userEvent.setup();
    const calls = backend();
    render(<Settings />);
    await user.click(await screen.findByRole("button", { name: "Ouvrir le dossier des journaux" }));
    await waitFor(() => expect(calls.some((c) => c.cmd === "logs_open_folder")).toBe(true));
  });

  it("explains when the logs folder cannot be opened", async () => {
    const user = userEvent.setup();
    backend({
      logs_open_folder: () => {
        throw { code: "logs_folder_open_failed", params: {} };
      },
    });
    render(<Settings />);
    await user.click(await screen.findByRole("button", { name: "Ouvrir le dossier des journaux" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Impossible d'ouvrir le dossier des journaux");
  });
});


it("persists the launcher window behavior", async () => {
  const calls = backend({
    settings_set_game_window_behavior: () => ({ ...VIEW, gameWindowBehavior: "minimize" }),
  });
  render(<Settings />);
  const selector = await screen.findByRole("combobox", { name: "Au démarrage de Minecraft" });
  await userEvent.selectOptions(selector, "minimize");
  await waitFor(() => expect(calls).toContainEqual({
    cmd: "settings_set_game_window_behavior", payload: { behavior: "minimize" },
  }));
  expect(selector instanceof HTMLSelectElement && selector.value).toBe("minimize");
});
