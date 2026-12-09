import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { ConfirmDialog } from "../components/ConfirmDialog";
import { ErrorNotice } from "../components/ErrorNotice";
import { ProgressBar } from "../components/ProgressBar";
import { formatBytes } from "../format";
import {
  appInfo,
  dataDirAdopt,
  dataDirMove,
  dataDirPick,
  logsOpenFolder,
  settingsGet,
  settingsSetGameWindowBehavior,
  settingsSetMaxMemory,
} from "../ipc/commands";
import { toLauncherError } from "../ipc/errors";
import { onMoveProgress } from "../ipc/events";
import type { DataDirCandidate } from "../ipc/generated/DataDirCandidate";
import type { IpcError } from "../ipc/generated/IpcError";
import type { GameWindowBehavior } from "../ipc/generated/GameWindowBehavior";
import type { MovePhase } from "../ipc/generated/MovePhase";
import type { MoveProgress } from "../ipc/generated/MoveProgress";
import type { SettingsView } from "../ipc/generated/SettingsView";
import page from "./Page.module.css";
import styles from "./Settings.module.css";

/** Saving waits for the player to stop moving the slider. */
const MEMORY_SAVE_DELAY_MS = 400;
const MIB = 1024 * 1024;
const WINDOW_BEHAVIORS = ["keep_visible", "minimize", "close_window"] as const satisfies readonly GameWindowBehavior[];

type Notice = "moved" | "adopted" | null;

export function Settings() {
  const { t } = useTranslation();
  const [view, setView] = useState<SettingsView | null>(null);
  const [version, setVersion] = useState<string | null>(null);
  const [memory, setMemory] = useState(0);
  const [error, setError] = useState<IpcError | null>(null);
  const [candidate, setCandidate] = useState<DataDirCandidate | null>(null);
  const [progress, setProgress] = useState<MoveProgress | null>(null);
  const [moving, setMoving] = useState(false);
  const [notice, setNotice] = useState<Notice>(null);
  const [savingWindow, setSavingWindow] = useState(false);
  const memoryLabelId = useId();
  const saveTimer = useRef<ReturnType<typeof setTimeout> | undefined>(undefined);

  const applyView = useCallback((next: SettingsView) => {
    setView(next);
    setMemory(next.maxMemoryMib);
  }, []);

  useEffect(() => {
    settingsGet()
      .then(applyView)
      .catch((raw: unknown) => setError(toLauncherError(raw).ipc));
    appInfo()
      .then((info) => setVersion(info.version))
      .catch(() => undefined);
    return () => clearTimeout(saveTimer.current);
  }, [applyView]);

  const fail = (raw: unknown) => setError(toLauncherError(raw).ipc);

  const changeMemory = (mib: number) => {
    setMemory(mib);
    setError(null);
    clearTimeout(saveTimer.current);
    saveTimer.current = setTimeout(() => {
      settingsSetMaxMemory(mib).then((next) => {
        setView((previous) => previous && { ...previous, maxMemoryMib: next.maxMemoryMib });
      }).catch(fail);
    }, MEMORY_SAVE_DELAY_MS);
  };

  const changeWindowBehavior = async (value: string) => {
    const behavior = WINDOW_BEHAVIORS.find((option) => option === value);
    if (!behavior) return;
    setSavingWindow(true);
    setError(null);
    try {
      const next = await settingsSetGameWindowBehavior(behavior);
      setView((previous) => previous && { ...previous, gameWindowBehavior: next.gameWindowBehavior });
    } catch (raw) {
      fail(raw);
    } finally {
      setSavingWindow(false);
    }
  };

  const pick = async () => {
    setError(null);
    setNotice(null);
    try {
      const picked = await dataDirPick();
      if (picked === null) {
        return;
      }
      if (view?.dataDirState === "unavailable") {
        // Nothing to move: adopt the folder directly.
        applyView(await dataDirAdopt(picked.path));
        setNotice("adopted");
      } else {
        setCandidate(picked);
      }
    } catch (raw) {
      fail(raw);
    }
  };

  const move = async (target: DataDirCandidate) => {
    setCandidate(null);
    setMoving(true);
    setProgress(null);
    const unlisten = await onMoveProgress(setProgress).catch(() => undefined);
    try {
      applyView(await dataDirMove(target.path));
      setNotice("moved");
    } catch (raw) {
      fail(raw);
    } finally {
      unlisten?.();
      setMoving(false);
      setProgress(null);
    }
  };

  const useDefault = async () => {
    setError(null);
    try {
      applyView(await dataDirAdopt(null));
      setNotice("adopted");
    } catch (raw) {
      fail(raw);
    }
  };

  const openLogs = async () => {
    setError(null);
    try {
      await logsOpenFolder();
    } catch (raw) {
      fail(raw);
    }
  };

  const phaseLabel = (phase: MovePhase): string => {
    switch (phase) {
      case "copying":
        return t("settings.dataDir.phase.copying");
      case "verifying":
        return t("settings.dataDir.phase.verifying");
      case "cleaning":
        return t("settings.dataDir.phase.cleaning");
      default: {
        const unreachable: never = phase;
        return unreachable;
      }
    }
  };

  const percent = (p: MoveProgress): number => {
    if (p.totalBytes > 0) {
      return (p.doneBytes / p.totalBytes) * 100;
    }
    return p.totalFiles > 0 ? (p.doneFiles / p.totalFiles) * 100 : 100;
  };

  return (
    <section className={page.page}>
      <h1 className={page.title}>{t("settings.title")}</h1>

      {error === null ? null : <ErrorNotice error={error} />}

      {view === null ? null : (
        <>
          <section className={styles.group}>
            <h2 className={styles.groupTitle}>{t("settings.memory.title")}</h2>
            <label className={styles.field}>
              <span className={styles.fieldHeader}>
                <span id={memoryLabelId}>{t("settings.memory.label")}</span>
                <span className={styles.value}>{formatBytes(memory * MIB)}</span>
              </span>
              <input
                type="range"
                aria-labelledby={memoryLabelId}
                className={styles.slider}
                min={view.memory.minMib}
                max={view.memory.maxMib}
                step={view.memory.stepMib}
                value={memory}
                disabled={view.memory.minMib === view.memory.maxMib}
                onChange={(event) => changeMemory(Number(event.target.value))}
              />
            </label>
            <p className={styles.help}>{t("settings.memory.help")}</p>
            {view.memory.belowRecommended ? (
              <p className={styles.warning}>
                {t("settings.memory.lowRam", { total: formatBytes(view.memory.totalMib * MIB) })}
              </p>
            ) : null}
          </section>

          <section className={styles.group}>
            <label className={styles.field}>
              <span>{t("settings.gameWindow.label")}</span>
              <select className={styles.select} value={view.gameWindowBehavior} disabled={savingWindow || moving}
                onChange={(event) => void changeWindowBehavior(event.currentTarget.value)}>
                {WINDOW_BEHAVIORS.map((behavior) => (
                  <option key={behavior} value={behavior}>{t(`settings.gameWindow.${behavior}`)}</option>
                ))}
              </select>
            </label>
          </section>

          <section className={styles.group}>
            <h2 className={styles.groupTitle}>{t("settings.dataDir.title")}</h2>
            <p className={styles.help}>{t("settings.dataDir.help")}</p>
            <p className={styles.path}>
              <code>{view.dataDir}</code>
              {view.dataDirIsDefault ? <span className={styles.badge}>{t("settings.dataDir.default")}</span> : null}
            </p>

            {view.dataDirState === "unavailable" ? (
              <div className={styles.warningBox}>
                <p>{t("settings.dataDir.unavailable")}</p>
                <div className={styles.actions}>
                  <button type="button" className={styles.button} onClick={() => void pick()}>
                    {t("settings.dataDir.chooseOther")}
                  </button>
                  <button type="button" className={styles.button} onClick={() => void useDefault()}>
                    {t("settings.dataDir.useDefault")}
                  </button>
                </div>
              </div>
            ) : (
              <div className={styles.actions}>
                <button
                  type="button"
                  className={styles.button}
                  disabled={moving || candidate !== null}
                  onClick={() => void pick()}
                >
                  {t("settings.dataDir.change")}
                </button>
              </div>
            )}

            {candidate === null ? null : (
              <ConfirmDialog
                title={t("settings.dataDir.confirmTitle")}
                confirmLabel={t("settings.dataDir.confirm")}
                cancelLabel={t("settings.dataDir.cancel")}
                onConfirm={() => void move(candidate)}
                onCancel={() => setCandidate(null)}
              >
                <p>{t("settings.dataDir.confirmBody", { size: formatBytes(candidate.contentBytes) })}</p>
                <p>
                  <code>{candidate.path}</code>
                </p>
                <p>{t("settings.dataDir.confirmNote")}</p>
              </ConfirmDialog>
            )}

            {moving ? (
              <div aria-live="polite" className={styles.progress}>
                {progress === null ? (
                  <p>{t("settings.dataDir.phase.copying")}</p>
                ) : (
                  <ProgressBar
                    label={phaseLabel(progress.phase)}
                    percent={percent(progress)}
                    detail={t("settings.dataDir.progress", {
                      done: formatBytes(progress.doneBytes),
                      total: formatBytes(progress.totalBytes),
                    })}
                  />
                )}
              </div>
            ) : null}

            {notice === null ? null : (
              <p role="status" className={styles.success}>
                {notice === "moved" ? t("settings.dataDir.moved") : t("settings.dataDir.adopted")}
              </p>
            )}
          </section>

          <section className={styles.group}>
            <h2 className={styles.groupTitle}>{t("settings.logs.title")}</h2>
            <p className={styles.help}>{t("settings.logs.help")}</p>
            <div className={styles.actions}>
              <button type="button" className={styles.button} onClick={() => void openLogs()}>
                {t("settings.logs.open")}
              </button>
            </div>
          </section>
        </>
      )}

      {version === null ? null : <p className={styles.version}>{t("settings.version", { version })}</p>}
    </section>
  );
}
