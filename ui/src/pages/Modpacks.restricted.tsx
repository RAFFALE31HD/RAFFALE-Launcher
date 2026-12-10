import { useCallback, useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { ConfirmDialog } from "../components/ConfirmDialog";
import { ErrorNotice } from "../components/ErrorNotice";
import { restrictedCatalogGet, restrictedCatalogRefresh, restrictedGameGet, restrictedInstall, restrictedPlay, restrictedWorlds } from "../ipc/commands";
import { toLauncherError } from "../ipc/errors";
import { onAccountsChanged, onRestrictedGameChanged } from "../ipc/events";
import type { CompatibilityMode } from "../ipc/generated/CompatibilityMode";
import type { InstanceSelector } from "../ipc/generated/InstanceSelector";
import type { IpcError } from "../ipc/generated/IpcError";
import type { RestrictedCard } from "../ipc/generated/RestrictedCard";
import type { RestrictedCatalog } from "../ipc/generated/RestrictedCatalog";
import type { SessionSnapshot } from "../ipc/generated/SessionSnapshot";
import styles from "./Modpacks.module.css";

type ScopedCatalog = {
  catalog: RestrictedCatalog;
  epoch: number;
  signal: AbortSignal;
};

export function useRestrictedCatalog() {
  const [view, setView] = useState<ScopedCatalog | null>(null);
  const [issue, setIssue] = useState<IpcError | null>(null);
  const refresh = useRef<(() => Promise<void>) | null>(null);
  const reload = useCallback(async () => { await refresh.current?.(); }, []);

  useEffect(() => {
    let scope = new AbortController();
    let epoch = 0;
    let request = 0;

    async function load(readCache: boolean) {
      const signal = scope.signal;
      if (signal.aborted) return;
      const id = ++request;
      const scopeEpoch = epoch;
      const current = () => !signal.aborted && id === request;
      function accept(catalog: RestrictedCatalog | null) {
        if (current()) setView(catalog === null ? null : { catalog, epoch: scopeEpoch, signal });
      }

      setIssue(null);
      if (readCache) {
        try {
          accept(await restrictedCatalogGet());
        } catch {
          // The live refresh can recover an unavailable cached view.
        }
      }
      if (!current()) return;
      try {
        accept(await restrictedCatalogRefresh());
      } catch (raw) {
        if (current()) {
          setView(null);
          setIssue(toLauncherError(raw).ipc);
        }
      }
    }

    function accountChanged() {
      if (scope.signal.aborted) return;
      scope.abort();
      scope = new AbortController();
      epoch += 1;
      setView(null);
      void load(true);
    }

    const subscription = onAccountsChanged(accountChanged);
    void subscription.then(() => {
      if (scope.signal.aborted) return;
      refresh.current = () => load(false);
      if (request === 0) void load(true);
    }).catch((raw: unknown) => {
      if (!scope.signal.aborted) setIssue(toLauncherError(raw).ipc);
    });

    return () => {
      scope.abort();
      refresh.current = null;
      void subscription.then((stop) => stop()).catch(() => {});
    };
  }, []);

  return { view, issue, reload };
}

function useRestrictedGame(instance: InstanceSelector | null, selectionRevision: number, signal: AbortSignal) {
  const playAction = useRef<(() => Promise<void>) | null>(null);
  const play = useCallback(async () => { await playAction.current?.(); }, []);
  const [session, setSession] = useState<SessionSnapshot | null>(null);
  const [issue, setIssue] = useState<IpcError | null>(null);
  const { packId, dataRootRevision, generation } = instance ?? {};

  useEffect(() => {
    if (packId === undefined || dataRootRevision === undefined || generation === undefined) return undefined;
    const selector = { packId, dataRootRevision, generation };
    let active = true;
    let subscribed = false;
    let request = 0;
    let latest: SessionSnapshot | null = null;
    const current = () => active && !signal.aborted;

    function accept(next: SessionSnapshot | null, replace: boolean) {
      if (!current() || (next && (next.packId !== packId || next.dataRootRevision !== dataRootRevision))) return;
      if (latest && next && latest.sessionId === next.sessionId) {
        if (next.revision <= latest.revision) return;
      } else if (!replace) {
        return;
      }
      latest = next;
      setSession(next);
    }

    async function read() {
      if (!current()) return;
      const id = ++request;
      try {
        const next = await restrictedGameGet(selectionRevision, selector);
        accept(next, id === request);
        if (current() && id === request) setIssue(null);
      } catch (raw) {
        if (current() && id === request) setIssue(toLauncherError(raw).ipc);
      }
    }

    playAction.current = async () => {
      if (!current()) return;
      const previous = latest?.sessionId;
      const next = await restrictedPlay(selectionRevision, selector);
      if (!current()) return;
      const before = latest;
      accept(next, before === null || before.sessionId === previous);
      if (next === latest && before?.sessionId !== next.sessionId) ++request;
      setIssue(null);
    };
    const subscription = onRestrictedGameChanged((revision) => {
      if (subscribed && revision === selectionRevision) void read();
    });
    void subscription.then(() => {
      subscribed = true;
      void read();
    }).catch((raw: unknown) => {
      if (current()) setIssue(toLauncherError(raw).ipc);
    });
    return () => {
      active = false;
      playAction.current = null;
      void subscription.then((stop) => stop()).catch(() => {});
    };
  }, [dataRootRevision, generation, packId, selectionRevision, signal]);

  return { session, issue, play };
}

export function RestrictedControls({ entry, selectionRevision, revision, signal, reload }: {
  entry: RestrictedCard;
  selectionRevision: number;
  revision: number;
  signal: AbortSignal;
  reload: () => Promise<void>;
}) {
  const { t } = useTranslation();
  const { advertised, card, installed, installedStatus } = entry;
  const mounted = useRef(false);
  const requesting = useRef(false);
  const [pending, setPending] = useState<"install" | "play" | "worlds" | "retry" | null>(null);
  const [issue, setIssue] = useState<IpcError | null>(null);
  const [compatibilityOpen, setCompatibilityOpen] = useState(false);
  const game = useRestrictedGame(installedStatus === "eligible" ? installed : null, selectionRevision, signal);
  const { session } = game;
  const gameBusy = session !== null && session.stage !== "exited_normally" && session.stage !== "crashed"
    && session.stage !== "start_failed";
  const canInstall = advertised && (installed === null || card.localState === "update_available");
  const recovery = installedStatus === "revoked" || installedStatus === "unavailable" || installedStatus === "incomplete"
    ? installedStatus : null;
  const retryX64 = issue?.code === "install_java_unavailable" && issue.params.compatibilityMode === "x64_emulation";
  const lastIssue = issue ?? game.issue ?? session?.issue;
  const status = installed === null ? "catalog.localState.not_installed"
    : canInstall ? "catalog.localState.update_available" : "modpacks.restricted.installed";

  useEffect(() => {
    mounted.current = true;
    return () => { mounted.current = false; };
  }, []);

  async function run(kind: NonNullable<typeof pending>, action: () => Promise<void>) {
    if (!mounted.current || signal.aborted || requesting.current) return;
    requesting.current = true;
    setPending(kind);
    setIssue(null);
    try {
      await action();
    } catch (raw) {
      if (mounted.current && !signal.aborted) setIssue(toLauncherError(raw).ipc);
    } finally {
      requesting.current = false;
      if (mounted.current && !signal.aborted) setPending(null);
    }
  }

  function install(compatibility: CompatibilityMode) {
    return run("install", async () => {
      await restrictedInstall(selectionRevision, card.id, revision, compatibility);
      if (mounted.current && !signal.aborted) await reload();
    });
  }

  return (
    <div className={styles.installation}>
      {recovery === null ? <span>{t(status)}</span> : <p role="status">{t(`modpacks.restricted.${recovery}`)}</p>}
      {pending === "install" ? <p role="status">{t("modpacks.restricted.installing")}</p> : null}
      {pending === "play" ? <p role="status">{t("launch.pending")}</p> : null}
      {session ? <p role="status">{t(`launch.stage.${session.stage}`)}</p> : null}
      {lastIssue ? <ErrorNotice error={lastIssue} /> : null}
      <div className={styles.instanceActions}>
        {canInstall ? (
          <button className={styles.button} type="button" disabled={pending !== null || gameBusy}
            onClick={() => { if (retryX64) setCompatibilityOpen(true); else void install("native"); }}>
            {t(retryX64 ? "installation.compatibility.offer" : installed === null ? "modpacks.install" : "modpacks.update")}
          </button>
        ) : null}
        {installed !== null && installedStatus === "eligible" ? (
          <button className={styles.button} type="button" disabled={pending !== null || gameBusy}
            onClick={() => void run("play", game.play)}>{t("launch.play")}</button>
        ) : null}
        {installed !== null ? (
          <button className={styles.button} type="button" disabled={pending !== null}
            onClick={() => void run("worlds", () => restrictedWorlds(selectionRevision, installed))}>
            {t("modpacks.restricted.worlds")}
          </button>
        ) : null}
        {recovery === null ? null : (
          <button className={styles.button} type="button" disabled={pending !== null}
            onClick={() => void run("retry", reload)}>{t("modpacks.restricted.retry")}</button>
        )}
      </div>
      {canInstall && !gameBusy && compatibilityOpen ? (
        <ConfirmDialog title={t("installation.compatibility.title")}
          confirmLabel={t("installation.compatibility.confirm")} cancelLabel={t("installation.compatibility.cancel")}
          onCancel={() => setCompatibilityOpen(false)}
          onConfirm={() => {
            setCompatibilityOpen(false);
            void install("x64_emulation");
          }}>{t("installation.compatibility.details")}</ConfirmDialog>
      ) : null}
    </div>
  );
}
