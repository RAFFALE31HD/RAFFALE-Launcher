import { emit } from "@tauri-apps/api/event";
import { act, render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import type { ModpackInstanceOptions } from "../ipc/generated/ModpackInstanceOptions";
import { Modpacks } from "./Modpacks";
import { instance, mockModpacks, operation } from "./Modpacks.test-support";

const installed = instance({ status: "complete", generation: 7, installedVersion: "2" });
const folder = "mods/public.jar";
const supplement = "mods/member.jar";
const publicOptions: ModpackInstanceOptions = {
  packId: installed.packId, generation: 7,
  items: [{ optionId: "public", displayPath: folder, enabled: true, pendingEnabled: null }],
};
const protectedOptions = (pendingEnabled: boolean | null = null): ModpackInstanceOptions => ({
  packId: installed.packId, generation: 7,
  items: [{ optionId: "member", displayPath: supplement, enabled: true, pendingEnabled }],
});
const access = (selectionRevision: number) => ({ selectionRevision, revision: 1, cards: [] });
type MockHandler = Parameters<typeof mockModpacks>[1];

function deferred<T>() {
  let resolve!: (value: T) => void;
  let reject!: (reason: unknown) => void;
  const promise = new Promise<T>((accept, decline) => { resolve = accept; reject = decline; });
  return { promise, resolve, reject };
}

function renderInstalled(handler: MockHandler) {
  mockModpacks(() => ({ instances: [installed], retainedFolders: [] }), (command, args) => {
    if (command === "modpack_instance_options") return publicOptions;
    return handler(command, args);
  });
  render(<Modpacks />);
}

it("adds protected options to the installed section only for the current eligible account", async () => {
  let scope: ReturnType<typeof access> | null = null;
  let pendingEnabled: boolean | null = null;
  const calls = vi.fn<MockHandler>();
  renderInstalled((command, args) => {
    calls(command, args);
    if (command === "restricted_catalog_get" || command === "restricted_catalog_refresh") return scope;
    if (command === "restricted_instance_options") return protectedOptions(pendingEnabled);
    if (command === "modpack_set_optional") return operation({ state: "succeeded" });
    if (command === "restricted_set_optional") {
      pendingEnabled = false;
      return undefined;
    }
    return null;
  });
  const user = userEvent.setup();
  await user.click(await screen.findByRole("button", { name: "Options installées" }));
  const options = within(await screen.findByRole("region", { name: "Fichiers optionnels" }));
  const publicChoice = await options.findByRole("checkbox", { name: folder });
  expect(options.queryByRole("checkbox", { name: supplement })).toBeNull();
  expect(calls).not.toHaveBeenCalledWith("restricted_instance_options", expect.anything());

  scope = access(3);
  await act(async () => { await emit("accounts-changed"); });
  const protectedChoice = await options.findByRole("checkbox", { name: supplement });
  expect(options.getByRole("checkbox", { name: folder })).toBe(publicChoice);
  expect(calls).toHaveBeenCalledWith("restricted_instance_options", { selectionRevision: 3, packId: "fabric" });
  await user.click(protectedChoice);
  expect(calls).toHaveBeenCalledWith("restricted_set_optional", {
    selectionRevision: 3, packId: "fabric", generation: 7, optionId: "member", enabled: false,
  });
  expect(await options.findByText("Désactivation en attente")).toBeTruthy();

  scope = null;
  await act(async () => { await emit("accounts-changed"); });
  expect(options.queryByRole("checkbox", { name: /member\.jar/ })).toBeNull();
  await user.click(options.getByRole("checkbox", { name: folder }));
  expect(calls).toHaveBeenCalledWith("modpack_set_optional", {
    packId: "fabric", generation: 7, optionId: "public", enabled: false,
  });
});

it("scopes French supplement errors and discards old reads and mutations after an account switch", async () => {
  let scope: ReturnType<typeof access> | null = access(3);
  const staleRead = deferred<ModpackInstanceOptions>();
  const staleMutation = deferred<void>();
  let read: () => ModpackInstanceOptions | Promise<ModpackInstanceOptions> = () => protectedOptions();
  const calls = vi.fn<MockHandler>();
  renderInstalled((command, args) => {
    calls(command, args);
    if (command === "restricted_catalog_get" || command === "restricted_catalog_refresh") return scope;
    if (command === "restricted_instance_options") return read();
    if (command === "restricted_set_optional") return staleMutation.promise;
    return null;
  });
  const user = userEvent.setup();
  const toggle = await screen.findByRole("button", { name: "Options installées" });
  await user.click(toggle);
  const options = within(await screen.findByRole("region", { name: "Fichiers optionnels" }));
  await user.click(await options.findByRole("checkbox", { name: supplement }));

  read = () => staleRead.promise;
  await user.click(toggle);
  await user.click(toggle);
  await waitFor(() => expect(calls.mock.calls.filter(([command]) => command === "restricted_instance_options")).toHaveLength(2));
  scope = null;
  await act(async () => { await emit("accounts-changed"); });
  await act(async () => {
    staleRead.resolve(protectedOptions());
    staleMutation.reject({ code: "access_resource_unavailable", params: {} });
  });

  const reopened = within(screen.getByRole("region", { name: "Fichiers optionnels" }));
  expect(reopened.queryByRole("alert")).toBeNull();
  expect(reopened.queryByRole("checkbox", { name: supplement })).toBeNull();
  expect(reopened.getByRole("checkbox", { name: folder }).hasAttribute("disabled")).toBe(false);

  scope = access(5);
  read = () => { throw { code: "access_service_unavailable", params: {} }; };
  await act(async () => { await emit("accounts-changed"); });
  expect((await reopened.findByRole("alert")).textContent).toContain("Vérifiez votre connexion");
  expect(reopened.getByRole("checkbox", { name: folder }).hasAttribute("disabled")).toBe(false);
  scope = null;
  await act(async () => { await emit("accounts-changed"); });
  expect(reopened.queryByRole("alert")).toBeNull();
});
