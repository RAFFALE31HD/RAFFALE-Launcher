import i18n from "../i18n";

import { cleanup } from "@testing-library/react";
import { clearMocks } from "@tauri-apps/api/mocks";
import { afterEach } from "vitest";

// Importing the instance initializes the French catalog for every test.
void i18n;

afterEach(() => {
  cleanup();
  clearMocks();
});
