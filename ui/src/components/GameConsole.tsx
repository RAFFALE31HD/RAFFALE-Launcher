import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import {
  gameLaunchConsole, gameLaunchReport, type LaunchDiagnosticSelector,
} from "../ipc/commands";
import { toLauncherError } from "../ipc/errors";
import type { IpcError } from "../ipc/generated/IpcError";
import type { SessionSnapshot } from "../ipc/generated/SessionSnapshot";
import styles from "../pages/Modpacks.module.css";
import { ErrorNotice } from "./ErrorNotice";

type Text = { text: string; truncated: boolean };

async function readConsole(selection: LaunchDiagnosticSelector): Promise<Text> {
  const first = await gameLaunchConsole(selection, null, null);
  const lines = first.lines.map((line) => line.text);
  let { nextSequence, truncated } = first;
  truncated ||= first.gap;
  while (nextSequence < first.highWater) {
    const page = await gameLaunchConsole(selection, nextSequence, first.highWater);
    truncated ||= page.truncated || page.gap;
    if (page.nextSequence <= nextSequence) {
      truncated = true;
      break;
    }
    lines.push(...page.lines.map((line) => line.text));
    nextSequence = page.nextSequence;
  }
  return { text: lines.join("\n"), truncated };
}

async function readReport(selection: LaunchDiagnosticSelector): Promise<Text> {
  let page = await gameLaunchReport(selection, null);
  const pages = [page.text];
  while (page.nextCursor !== null) {
    const cursor = page.nextCursor;
    page = await gameLaunchReport(selection, cursor);
    if (page.nextCursor !== null && page.nextCursor <= cursor) {
      return { text: pages.join(""), truncated: true };
    }
    pages.push(page.text);
  }
  return { text: pages.join(""), truncated: page.truncated };
}

export function GameConsole({ snapshot, sequence }: { snapshot: SessionSnapshot; sequence: number }) {
  const { t } = useTranslation();
  const { packId, dataRootRevision, sessionId, diagnostics } = snapshot;
  const selection = { packId, dataRootRevision, sessionId };
  const [showConsole, setShowConsole] = useState(false);
  const [consoleText, setConsoleText] = useState<Text | null>(null);
  const [report, setReport] = useState<Text | null>(null);
  const [fallback, setFallback] = useState<Text | null>(null);
  const [copied, setCopied] = useState(false);
  const [reportLoading, setReportLoading] = useState(false);
  const [copying, setCopying] = useState(false);
  const [error, setError] = useState<IpcError | null>(null);
  const mounted = useRef(false);

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  useEffect(() => {
    if (!showConsole) return undefined;
    let current = true;
    // The sequence invalidates the retained snapshot. The first page supplies its high-water mark.
    void readConsole({ packId, dataRootRevision, sessionId }).then(
      (text) => { if (current) setConsoleText(text); },
      (raw: unknown) => { if (current) setError(toLauncherError(raw).ipc); },
    );
    return () => { current = false; };
    // oxlint-disable-next-line react/exhaustive-effect-dependencies
  }, [dataRootRevision, packId, sessionId, showConsole, sequence]);

  async function copy() {
    setCopying(true);
    setError(null);
    setCopied(false);
    setFallback(null);
    try {
      const text = await readConsole(selection);
      if (!mounted.current) return;
      try {
        const output = text.truncated ? `${t("launch.diagnostics.truncated")}\n${text.text}` : text.text;
        await navigator.clipboard.writeText(output);
        if (mounted.current) setCopied(true);
      } catch {
        if (mounted.current) setFallback(text);
      }
    } catch (raw) {
      if (mounted.current) setError(toLauncherError(raw).ipc);
    } finally {
      if (mounted.current) setCopying(false);
    }
  }

  async function toggleReport() {
    if (report) {
      setReport(null);
      return;
    }
    setError(null);
    setReportLoading(true);
    try {
      const text = await readReport(selection);
      if (mounted.current) setReport(text);
    } catch (raw) {
      if (mounted.current) setError(toLauncherError(raw).ipc);
    } finally {
      if (mounted.current) setReportLoading(false);
    }
  }

  function display(text: Text | null) {
    if (!text) return <p role="status">{t("launch.diagnostics.loading")}</p>;
    return (
      <>
        {text.truncated ? <p>{t("launch.diagnostics.truncated")}</p> : null}
        <pre className={styles.gameOutput}>{text.text}</pre>
      </>
    );
  }

  return (
    <>
      <div className={styles.instanceActions}>
        {snapshot.stage === "running" || diagnostics.consoleAvailable || showConsole ? (
          <button className={styles.button} type="button" aria-expanded={showConsole}
            onClick={() => setShowConsole((visible) => !visible)}>
            {t(showConsole ? "launch.diagnostics.hide" : "launch.diagnostics.show")}
          </button>
        ) : null}
        {diagnostics.consoleAvailable ? (
          <button className={styles.button} type="button" disabled={copying} onClick={() => void copy()}>
            {t("launch.diagnostics.copy")}
          </button>
        ) : null}
        {diagnostics.reportAvailable || report ? (
          <button className={styles.button} type="button" aria-expanded={report !== null}
            disabled={reportLoading} onClick={() => void toggleReport()}>
            {t(report ? "launch.diagnostics.hideReport" : "launch.diagnostics.report")}
          </button>
        ) : null}
      </div>
      {error ? <ErrorNotice error={error} /> : null}
      {copied ? <p role="status">{t("launch.diagnostics.copied")}</p> : null}
      {fallback ? <><p role="status">{t("launch.diagnostics.copyFallback")}</p>{display(fallback)}</> : null}
      {showConsole ? display(consoleText) : null}
      {report || reportLoading ? display(report) : null}
    </>
  );
}
