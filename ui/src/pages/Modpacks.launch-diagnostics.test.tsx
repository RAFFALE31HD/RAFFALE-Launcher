import { mockIPC } from "@tauri-apps/api/mocks";
import { fireEvent, render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { expect, it, vi } from "vitest";

import { GameConsole } from "../components/GameConsole";
import type { SessionSnapshot } from "../ipc/generated/SessionSnapshot";

const snapshot: SessionSnapshot = {
  packId: "fixture", dataRootRevision: "root-a", sessionId: "session-a", revision: 4,
  stage: "crashed", issue: null,
  diagnostics: { consoleAvailable: true, consoleTruncated: false, reportAvailable: true },
};

it("reads only the selected report and renders its content as text", async () => {
  const requests = vi.fn((command: string) => {
    if (command === "game_launch_report") {
      return { text: "<script>fixture report</script>", nextCursor: null, truncated: false };
    }
    return null;
  });
  mockIPC(requests);
  render(<GameConsole snapshot={snapshot} sequence={0} />);
  fireEvent.click(screen.getByRole("button", { name: "Voir le rapport d’arrêt" }));
  const report = await screen.findByText("<script>fixture report</script>");
  expect(report.tagName).toBe("PRE");
  expect(requests).toHaveBeenCalledWith("game_launch_report", {
    packId: "fixture", dataRootRevision: "root-a", sessionId: "session-a", cursor: null,
  });
});

it("offers selectable sanitized text when the clipboard is unavailable", async () => {
  const user = userEvent.setup();
  const clipboard = vi.spyOn(navigator.clipboard, "writeText").mockRejectedValueOnce(new Error("denied"));
  mockIPC((command) => {
    if (command === "game_launch_console") {
      return {
        lines: [{ sequence: 1, stream: "stderr", text: "[REDACTED]" }],
        nextSequence: 1, highWater: 1, truncated: false, gap: false,
      };
    }
    return null;
  });
  render(<GameConsole snapshot={snapshot} sequence={1} />);
  await user.click(screen.getByRole("button", { name: "Copier la console" }));
  expect(await screen.findByText("Sélectionnez le texte ci-dessous pour le copier.")).toBeTruthy();
  expect(await screen.findByText("[REDACTED]")).toBeTruthy();
  expect(clipboard).toHaveBeenCalledWith("[REDACTED]");
  clipboard.mockRestore();
});
