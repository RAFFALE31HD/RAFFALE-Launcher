import { mockIPC } from "@tauri-apps/api/mocks";
import { act, render, screen, waitFor } from "@testing-library/react";
import { expect, it, vi } from "vitest";

import { Accounts } from "./Accounts";

it("discovers the active attempt when visiting Accounts", async () => {
  const calls: string[] = [];
  mockIPC((command) => {
    calls.push(command);
    return command === "accounts_list"
      ? { revision: 0, activeUuid: null, accounts: [] }
      : { revision: 0, attempt: null };
  }, { shouldMockEvents: true });
  render(<Accounts />);
  await waitFor(() => expect(calls).toContain("accounts_attempt"));
  expect(screen.getByRole("button", { name: "Ajouter un compte" })).toBeTruthy();
});

it.each([
  ["empty", null],
  ["from an older attempt", { id: "older", phase: "success", device: null, error: null }],
])("ignores a delayed snapshot %s after a newer attempt event", async (_, oldAttempt) => {
  const { emit } = await import("@tauri-apps/api/event");
  let resolveOld: ((value: unknown) => void) | undefined;
  let requested = 0;
  mockIPC((command) => {
    if (command === "accounts_list") return { revision: 0, activeUuid: null, accounts: [] };
    if (command !== "accounts_attempt") return null;
    requested += 1;
    if (requested === 1) return new Promise((resolve) => { resolveOld = resolve; });
    return { revision: 2, attempt: { id: "new", phase: "fallback_available", device: null, error: null } };
  }, { shouldMockEvents: true });
  render(<Accounts />);
  await waitFor(() => expect(resolveOld).toBeDefined());
  await emit("accounts-attempt-changed", { revision: 2, attempt: { id: "new", phase: "fallback_available" } });
  expect(await screen.findByRole("button", { name: "Utiliser un code de connexion" })).toBeTruthy();
  await act(async () => {
    resolveOld?.({ revision: 0, attempt: oldAttempt });
  });
  await waitFor(() => {
    expect(screen.getByRole("button", { name: "Utiliser un code de connexion" })).toBeTruthy();
    expect(screen.getByRole("button", { name: "Ajouter un compte" }).hasAttribute("disabled")).toBe(true);
  });
});

it("loads device instructions from an equal-revision snapshot after a phase event", async () => {
  const { emit } = await import("@tauri-apps/api/event");
  const { default: userEvent } = await import("@testing-library/user-event");
  const calls: Array<{ command: string; payload: unknown }> = [];
  const attempt = { id: "device", phase: "device_pending", error: null, device: null };
  let revision = 0;
  mockIPC((command, payload) => {
    if (command === "accounts_list") return { revision: 0, activeUuid: null, accounts: [] };
    if (command === "accounts_cancel") {
      calls.push({ command, payload });
      return { revision: 2, attempt: { ...attempt, phase: "cancelled" } };
    }
    if (command !== "accounts_attempt") return null;
    if (revision === 0) return { revision, attempt: null };
    return {
      revision,
      attempt: {
        ...attempt,
        device: { userCode: "FIXTURE-123", verificationUri: "https://www.microsoft.com/devicelogin", expiresAt: Date.now() + 30000 },
      },
    };
  }, { shouldMockEvents: true });
  render(<Accounts />);
  await screen.findByRole("button", { name: "Ajouter un compte" });
  await act(async () => {
    revision = 1;
    await emit("accounts-attempt-changed", { revision, attempt: { id: attempt.id, phase: attempt.phase } });
  });
  expect(await screen.findByText("FIXTURE-123")).toBeTruthy();
  expect(screen.getByText("https://www.microsoft.com/devicelogin")).toBeTruthy();
  await userEvent.click(screen.getByRole("button", { name: "Annuler" }));
  await waitFor(() => expect(screen.queryByText("FIXTURE-123")).toBeNull());
  expect(calls).toEqual([{ command: "accounts_cancel", payload: { id: "device" } }]);
});

it("rediscovers the pending attempt on return and clears the code at expiry", async () => {
  vi.useFakeTimers();
  try {
    const device = {
      userCode: "FIXTURE-123",
      verificationUri: "https://www.microsoft.com/devicelogin",
      expiresAt: Date.now() + 1000,
    };
    mockIPC((command) => {
      if (command === "accounts_list") return { revision: 0, activeUuid: null, accounts: [] };
      return { revision: 1, attempt: { id: "device", phase: "device_pending", error: null, device } };
    }, { shouldMockEvents: true });
    const first = render(<Accounts />);
    await act(async () => {});
    expect(screen.queryByText(device.userCode)).toBeTruthy();
    first.unmount();
    render(<Accounts />);
    await act(async () => {});
    expect(screen.queryByText(device.userCode)).toBeTruthy();
    await act(async () => {
      vi.advanceTimersByTime(1000);
    });
    expect(screen.queryByText(device.userCode)).toBeNull();
  } finally {
    vi.useRealTimers();
  }
});
