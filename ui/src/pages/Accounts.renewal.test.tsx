import { mockIPC } from "@tauri-apps/api/mocks";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it } from "vitest";

import { Accounts } from "./Accounts";

it("offers targeted reauthentication without deleting an account", async () => {
  const args: unknown[] = [];
  mockIPC((command, payload) => {
    if (command === "accounts_list") return {
      revision: 1, activeUuid: "fixture", accounts: [{ uuid: "fixture", username: "Player", state: "reauthentication_required" }],
    };
    if (command === "accounts_add") args.push(payload);
    if (command === "accounts_avatar") return new ArrayBuffer(0);
    return { revision: 0, attempt: null };
  }, { shouldMockEvents: true });
  render(<Accounts />);
  await userEvent.click(await screen.findByRole("button", { name: "Se reconnecter" }));
  await waitFor(() => expect(args).toEqual([{ targetUuid: "fixture" }]));
  expect(screen.getByText("Player")).toBeTruthy();
});

it("keeps the selected account visible during an outage and retries it silently", async () => {
  const { emit } = await import("@tauri-apps/api/event");
  const { act } = await import("@testing-library/react");
  const retry: unknown[] = [];
  const account = { uuid: "fixture", username: "Player", state: "offline" };
  mockIPC((command, payload) => {
    if (command === "accounts_list") return { revision: 1, activeUuid: account.uuid, accounts: [account] };
    if (command === "accounts_avatar") return new ArrayBuffer(0);
    if (command === "accounts_retry") {
      retry.push(payload);
      return { revision: 3, activeUuid: account.uuid, accounts: [{ ...account, state: "checking" }] };
    }
    return { revision: 0, attempt: null };
  }, { shouldMockEvents: true });
  render(<Accounts />);
  const action = await screen.findByRole("button", { name: "Réessayer la connexion" });
  await act(async () => {
    await emit("accounts-operation-progress", { uuid: account.uuid, revision: 2, operation: "renewal", step: "offline" });
  });
  expect(screen.getByText("Hors ligne. Vérifiez votre connexion, puis réessayez.")).toBeTruthy();
  await userEvent.click(action);
  await waitFor(() => expect(retry).toEqual([{ uuid: account.uuid }]));
  expect(screen.getByText("Player")).toBeTruthy();
  expect(screen.queryByRole("button", { name: "Se reconnecter" })).toBeNull();
});
