import { useEffect, useState } from "react";

import styles from "./App.module.css";
import { RecoveryNotice } from "./components/RecoveryNotice";
import { Sidebar } from "./components/Sidebar";
import { appReady } from "./ipc/commands";
import { onDataDirRecovered } from "./ipc/events";
import type { RecoveryOutcome } from "./ipc/generated/RecoveryOutcome";
import { Accounts } from "./pages/Accounts";
import { Home } from "./pages/Home";
import { Modpacks } from "./pages/Modpacks";
import { Settings } from "./pages/Settings";
import type { Section } from "./sections";

function Content({ section }: { section: Section }) {
  switch (section) {
    case "home":
      return <Home />;
    case "modpacks":
      return <Modpacks />;
    case "accounts":
      return <Accounts />;
    case "settings":
      return <Settings />;
    default: {
      const unreachable: never = section;
      return unreachable;
    }
  }
}

export function App() {
  const [section, setSection] = useState<Section>("home");
  const [recovered, setRecovered] = useState<RecoveryOutcome | null>(null);

  useEffect(() => {
    let unlisten: (() => void) | undefined;
    let active = true;
    // Listen first: the shell emits the startup recovery outcome when `app_ready` arrives.
    // Effects run after the first paint, so the window is shown only once there is content (R14).
    // Outside Tauri (plain `vite` in a browser) both calls fail; nothing to do then.
    onDataDirRecovered((payload) => setRecovered(payload.outcome))
      .then((fn) => {
        if (active) {
          unlisten = fn;
        } else {
          fn();
        }
      })
      .catch(() => undefined)
      .finally(() => {
        appReady().catch(() => undefined);
      });
    return () => {
      active = false;
      unlisten?.();
    };
  }, []);

  return (
    <div className={styles.shell}>
      <Sidebar current={section} onSelect={setSection} />
      <main className={styles.content}>
        {recovered === null ? null : <RecoveryNotice outcome={recovered} onDismiss={() => setRecovered(null)} />}
        <Content section={section} />
      </main>
    </div>
  );
}
