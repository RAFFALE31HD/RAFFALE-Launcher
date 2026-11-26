import { render, screen } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import { ErrorNotice } from "./ErrorNotice";

describe("ErrorNotice", () => {
  it("shows the French message first, then the code in a secondary element", () => {
    render(<ErrorNotice error={{ code: "data_dir_not_empty", params: {} }} />);
    const alert = screen.getByRole("alert");
    const message = screen.getByText(/contient déjà des fichiers/);
    const code = screen.getByText("Code : data_dir_not_empty");
    expect(alert.contains(message)).toBe(true);
    expect(message.compareDocumentPosition(code) & Node.DOCUMENT_POSITION_FOLLOWING).toBeTruthy();
  });

  it("copies only the code", async () => {
    const user = userEvent.setup();
    render(<ErrorNotice error={{ code: "internal", params: {} }} />);
    await user.click(screen.getByRole("button", { name: "Copier le code" }));
    expect(await navigator.clipboard.readText()).toBe("internal");
    expect(screen.getByText("Code copié")).toBeTruthy();
  });

  it("formats byte parameters for the player", () => {
    render(
      <ErrorNotice
        error={{
          code: "data_dir_insufficient_space",
          params: { requiredBytes: "3221225472", availableBytes: "1048576" },
        }}
      />,
    );
    expect(screen.getByText(/3 Go nécessaires, 1 Mo disponibles/)).toBeTruthy();
  });

  it("renders extra details below the message", () => {
    render(
      <ErrorNotice error={{ code: "browser_open_failed", params: { url: "https://twitch.tv/x" } }}>
        <code>https://twitch.tv/x</code>
      </ErrorNotice>,
    );
    expect(screen.getByText("https://twitch.tv/x")).toBeTruthy();
  });
});
