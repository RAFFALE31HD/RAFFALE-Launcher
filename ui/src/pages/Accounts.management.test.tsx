import { mockIPC } from "@tauri-apps/api/mocks";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";

import { Accounts } from "./Accounts";

it("retries pending removal without letting the row be selected", async () => {
  const calls: string[] = [];
  const view = { revision: 1, activeUuid: null, accounts: [{ uuid: "fixture", username: "Player", state: "removal_pending" }] };
  mockIPC((command) => {
    calls.push(command);
    if (command === "accounts_list") return view;
    if (command === "accounts_retry") return { ...view, revision: 2, accounts: [] };
    return { revision: 0, attempt: null };
  }, { shouldMockEvents: true });
  render(<Accounts />);
  const retry = await screen.findByRole("button", { name: "Réessayer la suppression" });
  expect(screen.queryByRole("button", { name: "Activer" })).toBeNull();
  await userEvent.click(retry);
  await waitFor(() => expect(calls).toContain("accounts_retry"));
  expect(await screen.findByText("Aucun compte enregistré.")).toBeTruthy();
});

it("selects and removes account identities through the typed account commands", async () => {
  const alpha = { uuid: "alpha", username: "Alpha", state: "ready" };
  const beta = { uuid: "beta", username: "Beta", state: "ready" };
  const calls: Array<{ command: string; payload: unknown }> = [];
  mockIPC((command, payload) => {
    if (command === "accounts_list") return { revision: 1, activeUuid: alpha.uuid, accounts: [alpha, beta] };
    if (command === "accounts_avatar") return new ArrayBuffer(0);
    if (command === "accounts_select") {
      calls.push({ command, payload });
      return { revision: 2, activeUuid: beta.uuid, accounts: [alpha, beta] };
    }
    if (command === "accounts_remove") {
      calls.push({ command, payload });
      return { revision: 3, activeUuid: null, accounts: [alpha] };
    }
    return { revision: 0, attempt: null };
  }, { shouldMockEvents: true });
  render(<Accounts />);
  const select = await screen.findAllByRole("button", { name: "Activer" });
  expect(select).toHaveLength(2);
  if (!select[1]) throw new Error("Missing second account selection");
  await userEvent.click(select[1]);
  await waitFor(() => expect(select[1]?.hasAttribute("disabled")).toBe(true));
  const remove = screen.getAllByRole("button", { name: "Supprimer" });
  if (!remove[1]) throw new Error("Missing second account removal");
  await userEvent.click(remove[1]);
  await waitFor(() => expect(screen.queryByText("Beta")).toBeNull());
  expect(screen.getByText("Alpha")).toBeTruthy();
  expect(calls).toEqual([
    { command: "accounts_select", payload: { uuid: "beta" } },
    { command: "accounts_remove", payload: { uuid: "beta" } },
  ]);
});

it("keeps the newer selection when a previous list request resolves late", async () => {
  const { emit } = await import("@tauri-apps/api/event");
  const { act } = await import("@testing-library/react");
  const alpha = { uuid: "alpha", username: "Alpha", state: "ready" };
  const beta = { uuid: "beta", username: "Beta", state: "ready" };
  const older = { revision: 1, activeUuid: alpha.uuid, accounts: [alpha, beta] };
  let resolveOld: ((value: unknown) => void) | undefined;
  let readCount = 0;
  mockIPC((command) => {
    if (command === "accounts_avatar") return new ArrayBuffer(0);
    if (command === "accounts_list") {
      readCount += 1;
      if (readCount === 1) return new Promise((resolve) => { resolveOld = resolve; });
      return { ...older, revision: 2, activeUuid: beta.uuid };
    }
    return { revision: 0, attempt: null };
  }, { shouldMockEvents: true });
  render(<Accounts />);
  await waitFor(() => expect(resolveOld).toBeDefined());
  await act(async () => {
    await emit("accounts-changed");
  });
  await screen.findByText("Beta");
  await act(async () => {
    resolveOld?.(older);
  });
  const select = screen.getAllByRole("button", { name: "Activer" });
  expect(select[0]?.hasAttribute("disabled")).toBe(false);
  expect(select[1]?.hasAttribute("disabled")).toBe(true);
});
