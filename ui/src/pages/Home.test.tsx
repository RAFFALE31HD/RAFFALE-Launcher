import { mockIPC } from "@tauri-apps/api/mocks";
import { render, screen, waitFor } from "@testing-library/react";
import userEvent from "@testing-library/user-event";
import { describe, expect, it } from "vitest";

import socialConfig from "../../../crates/launcher-core/config/social-links.json";
import i18n from "../i18n";
import type { SocialLinkView } from "../ipc/generated/SocialLinkView";
import { Home } from "./Home";

const LINKS: SocialLinkView[] = [
  { id: "twitch", network: "twitch", labelKey: "social.twitch" },
  { id: "discord", network: "discord", labelKey: "social.discord" },
];

type Invocation = { cmd: string; payload: unknown };

function mockBackend(links: SocialLinkView[], openError?: unknown): Invocation[] {
  const calls: Invocation[] = [];
  mockIPC((cmd, payload) => {
    calls.push({ cmd, payload });
    if (cmd === "social_links_list") {
      return links;
    }
    if (cmd === "social_link_open" && openError !== undefined) {
      throw openError;
    }
    return null;
  });
  return calls;
}

describe("Home social links", () => {
  it("lists the links with their French labels, in order", async () => {
    mockBackend(LINKS);
    render(<Home />);
    const list = await screen.findByRole("list", { name: "Réseaux sociaux" });
    const buttons = Array.from(list.querySelectorAll("button")).map((b) => b.textContent);
    expect(buttons).toEqual(["Twitch", "Discord"]);
  });

  it("opens a link by sending only its id", async () => {
    const user = userEvent.setup();
    const calls = mockBackend(LINKS);
    render(<Home />);
    await user.click(await screen.findByRole("button", { name: "Twitch" }));
    await waitFor(() =>
      expect(calls.filter((c) => c.cmd === "social_link_open")).toEqual([
        { cmd: "social_link_open", payload: { id: "twitch" } },
      ]),
    );
  });

  it("shows the address to copy when the browser cannot be opened", async () => {
    const user = userEvent.setup();
    mockBackend(LINKS, { code: "browser_open_failed", params: { url: "https://www.twitch.tv/raffale" } });
    render(<Home />);
    await user.click(await screen.findByRole("button", { name: "Twitch" }));
    const alert = await screen.findByRole("alert");
    expect(alert.textContent).toContain("Impossible d'ouvrir votre navigateur");
    expect(screen.getByText("https://www.twitch.tv/raffale")).toBeTruthy();
    expect(alert.textContent).toContain("browser_open_failed");
  });

  it("hides the whole social section when there is no link", async () => {
    const calls = mockBackend([]);
    render(<Home />);
    await waitFor(() => expect(calls.some((c) => c.cmd === "social_links_list")).toBe(true));
    expect(screen.queryByRole("heading", { name: "Réseaux sociaux" })).toBeNull();
    expect(screen.queryByRole("list", { name: "Réseaux sociaux" })).toBeNull();
  });

  it("has a French label for every link of the embedded configuration", () => {
    for (const link of socialConfig.links) {
      expect(i18n.exists(link.labelKey), link.labelKey).toBe(true);
    }
    for (const key of ["social.twitch", "social.youtube", "social.discord", "social.instagram"]) {
      expect(i18n.exists(key), key).toBe(true);
    }
  });
});
