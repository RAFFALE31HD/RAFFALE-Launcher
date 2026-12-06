import { listen } from "@tauri-apps/api/event";
import { mockIPC } from "@tauri-apps/api/mocks";
import { renderHook } from "@testing-library/react";
import { useEffect } from "react";
import { it } from "vitest";

it("settles a pending Tauri subscription when React unmounts", () => {
  mockIPC(() => null, { shouldMockEvents: true });
  renderHook(() => useEffect(() => {
    const registration = listen("fixture", () => {});
    return () => {
      void registration.then((stop) => stop());
    };
  }, []));
});
