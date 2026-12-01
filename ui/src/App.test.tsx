import { mockIPC } from "@tauri-apps/api/mocks";
import { render, screen, waitFor, within } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { beforeEach, describe, expect, it } from "vitest";

import { App } from "./App";

let calls: string[] = [];

beforeEach(() => {
  calls = [];
  mockIPC((cmd) => {
    calls.push(cmd);
    switch (cmd) {
      case "social_links_list":
        return [];
      case "accounts_list":
        return { revision: 0, activeUuid: null, accounts: [] };
      case "accounts_attempt":
        return { revision: 0, attempt: null };
      case "catalog_get":
      case "catalog_refresh":
        return { snapshotRevision: 1, publicationRevision: 1, freshness: "fresh", refreshing: false, issue: null, cards: [] };
      case "app_info":
        return { version: "0.1.0" };
      default:
        return null;
    }
  }, { shouldMockEvents: true });
});

describe("App shell", () => {
  it("shows Home by default with the four sections in order", () => {
    render(<App />);
    const nav = screen.getByRole("navigation", { name: "Navigation principale" });
    const items = within(nav).getAllByRole("button");
    expect(items.map((b) => b.textContent)).toEqual(["Accueil", "Modpacks", "Comptes", "Paramètres"]);
    expect(within(nav).getByRole("button", { name: "Accueil" }).getAttribute("aria-current")).toBe("page");
    expect(screen.getByRole("heading", { level: 1, name: "RAFFALE Launcher" })).toBeTruthy();
  });

  it("switches sections and marks the active entry", async () => {
    const user = userEvent.setup();
    render(<App />);
    const nav = screen.getByRole("navigation", { name: "Navigation principale" });

    await user.click(within(nav).getByRole("button", { name: "Comptes" }));
    expect(within(nav).getByRole("button", { name: "Comptes" }).getAttribute("aria-current")).toBe("page");
    expect(within(nav).getByRole("button", { name: "Accueil" }).getAttribute("aria-current")).toBeNull();
    expect(screen.getByRole("heading", { level: 1, name: "Comptes" })).toBeTruthy();

    await user.click(within(nav).getByRole("button", { name: "Paramètres" }));
    expect(screen.getByRole("heading", { level: 1, name: "Paramètres" })).toBeTruthy();
  });

  it("loads the public catalog only when Modpacks is visited", async () => {
    const user = userEvent.setup();
    render(<App />);
    expect(calls.some((command) => command.startsWith("catalog_"))).toBe(false);
    await user.click(screen.getByRole("button", { name: "Modpacks" }));
    expect(await screen.findByText("Aucun modpack public n’est disponible.")).toBeTruthy();
    expect(calls).toContain("catalog_refresh");
  });

  it("reports readiness once after the first render", async () => {
    render(<App />);
    await waitFor(() => expect(calls.filter((c) => c === "app_ready")).toHaveLength(1));
  });
});

describe("startup recovery notice", () => {
  it.each([
    ["rolled_back", "Rien n'a été perdu"],
    ["completed", "a été terminé"],
  ])("shows the %s outcome reported at startup", async (outcome, text) => {
    const { emit } = await import("@tauri-apps/api/event");
    const seen: string[] = [];
    mockIPC(
      (cmd) => {
        seen.push(cmd);
        return cmd === "social_links_list" ? [] : null;
      },
      { shouldMockEvents: true },
    );
    render(<App />);
    // The UI calls app_ready only once its listener is registered.
    await waitFor(() => expect(seen).toContain("app_ready"));
    await emit("data-dir-recovered", { outcome });
    expect((await screen.findByRole("status")).textContent).toContain(text);
  });
});
