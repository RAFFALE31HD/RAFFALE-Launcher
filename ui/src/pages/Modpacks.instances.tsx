import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { ConfirmDialog } from "../components/ConfirmDialog";
import { ErrorNotice } from "../components/ErrorNotice";
import {
  gameInstallGet, modpackCancel, modpackConfirmOverwrite, modpackDelete, modpackInstall,
  modpackInstanceOptions, modpackInstancesGet, modpackOpenFolder, modpackRepair, modpackResume,
  modpackSetOptional, modpackUpdate,
  restrictedInstanceOptions, restrictedSetOptional,
} from "../ipc/commands";
import { toLauncherError } from "../ipc/errors";
import { onGameInstallChanged, onModpackInstanceChanged, onModpackOperationProgress } from "../ipc/events";
import type { CompatibilityMode } from "../ipc/generated/CompatibilityMode";
import type { InstallView } from "../ipc/generated/InstallView";
import type { IpcError } from "../ipc/generated/IpcError";
import type { ModpackInstanceOptions } from "../ipc/generated/ModpackInstanceOptions";
import type { ModpackInstanceView } from "../ipc/generated/ModpackInstanceView";
import type { ModpackInstances } from "../ipc/generated/ModpackInstances";
import type { ModpackOption } from "../ipc/generated/ModpackOption";
import type { ModpackProgress } from "../ipc/generated/ModpackProgress";
import type { ModpackRetainedFolder } from "../ipc/generated/ModpackRetainedFolder";
import styles from "./Modpacks.module.css";
import { LaunchControls, useLaunch } from "./Modpacks.launch";

function isNewer(current: ModpackProgress | undefined, next: ModpackProgress) {
  return !current || next.operationId > current.operationId
    || (next.operationId === current.operationId && next.snapshotRevision > current.snapshotRevision);
}

export function useModpackInstances() {
  const [view, setView] = useState<ModpackInstances | null>(null);
  const [issue, setIssue] = useState<IpcError | null>(null);
  const [operations, setOperations] = useState<ReadonlyMap<string, ModpackProgress>>(new Map());
  const latest = useRef(new Map<string, ModpackProgress>());
  const readRevision = useRef(0);
  const subscribed = useRef(false);

  const merge = useCallback((next: ModpackProgress) => {
    if (!isNewer(latest.current.get(next.packId), next)) return false;
    latest.current.set(next.packId, next);
    setOperations(new Map(latest.current));
    return true;
  }, []);

  const refresh = useCallback(async () => {
    if (!subscribed.current) return;
    const revision = ++readRevision.current;
    try {
      const snapshot = await modpackInstancesGet();
      if (revision !== readRevision.current) return;
      setView(snapshot);
      setIssue(null);
      snapshot?.instances.forEach(({ operation }) => { if (operation) merge(operation); });
    } catch (raw) {
      if (revision === readRevision.current) {
        setView(null);
        setIssue(toLauncherError(raw).ipc);
      }
    }
  }, [merge]);

  const accept = useCallback((next: ModpackProgress) => {
    if (merge(next) && !isActive(next)) void refresh();
  }, [merge, refresh]);

  useEffect(() => {
    let mounted = true;
    const stops: (() => void)[] = [];
    const keep = (stop: () => void) => {
      if (mounted) stops.push(stop);
      else stop();
    };
    void Promise.all([
      onModpackOperationProgress((next) => {
        if (mounted) accept(next);
      }).then(keep),
      onModpackInstanceChanged((next) => {
        if (!mounted) return;
        merge(next);
        const current = latest.current.get(next.packId);
        if (current?.operationId === next.operationId && current.snapshotRevision === next.snapshotRevision) {
          void refresh();
        }
      }).then(keep),
    ]).then(() => {
      if (!mounted) return;
      subscribed.current = true;
      void refresh();
    }).catch((raw: unknown) => {
      if (mounted) setIssue(toLauncherError(raw).ipc);
    });

    return () => {
      mounted = false;
      subscribed.current = false;
      readRevision.current += 1;
      stops.forEach((stop) => stop());
    };
  }, [accept, merge, refresh]);

  return { view, issue, operations, refresh, accept };
}

export function isActive(progress: ModpackProgress | undefined) {
  return progress?.state === "running" || progress?.state === "awaiting_confirmation"
    || progress?.state === "cancelling";
}

type Target = { version: string; revision: number };
type RestrictedOptionsScope = { selectionRevision: number; revision: number; epoch: number; signal: AbortSignal };
type ControlsProps = {
  packId: string;
  name: string;
  instance: ModpackInstanceView | undefined;
  progress: ModpackProgress | undefined;
  target: Target | null;
  localReady: boolean;
  restrictedOptions: RestrictedOptionsScope | null;
  onProgress: (progress: ModpackProgress) => void;
  onRetained: (folder: ModpackRetainedFolder) => void;
};

function GameReadiness({ packId, version }: { packId: string; version: string }) {
  const { t } = useTranslation();
  const [game, setGame] = useState<InstallView | null>(null);
  useEffect(() => {
    let mounted = true;
    let stop: (() => void) | undefined;
    let revision = 0;
    const read = async () => {
      const request = ++revision;
      const value = await gameInstallGet(packId);
      if (mounted && request === revision) setGame(value);
    };
    void onGameInstallChanged((event) => {
      if (event.packId === packId) void read().catch(() => {});
    }).then(async (unlisten) => {
      if (!mounted) {
        unlisten();
        return;
      }
      stop = unlisten;
      await read();
    }).catch(() => {});
    return () => {
      mounted = false;
      stop?.();
    };
  }, [packId]);

  if (game?.packId !== packId || game.packVersion !== version) return null;
  if (game.readiness === "ready") return <span>{t("installation.ready")}</span>;
  if (game.readiness === "needs_repair") return <span>{t("installation.needsRepair")}</span>;
  return null;
}

function OperationProgress({ progress }: { progress: ModpackProgress }) {
  const { t, i18n } = useTranslation();
  if (!isActive(progress)) {
    return progress.state === "cancelled" ? <p role="status">{t("modpacks.cancelled")}</p> : null;
  }
  const files = progress.totalFiles === null
    ? t("installation.fileCount", { completed: progress.completedFiles })
    : t("installation.fileProgress", { completed: progress.completedFiles, total: progress.totalFiles });
  const rate = new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 })
    .format(progress.bytesPerSecond / 1_000_000);
  const status = progress.state === "running" ? t(`modpacks.phase.${progress.phase}`)
    : t(`modpacks.operation.${progress.state}`);
  return (
    <>
      <p role="status">{status}</p>
      <p>
        {files}
        {progress.bytesPerSecond > 0 ? <span className={styles.installSpeed}>{t("installation.speed", { rate })}</span> : null}
      </p>
      <progress aria-label={files}
        value={progress.totalBytes ? progress.completedBytes : undefined}
        max={progress.totalBytes || undefined} />
    </>
  );
}

type InstalledOptionsProps = {
  packId: string;
  generation: number;
  disabled: boolean;
};

function InstalledOption({ item, disabled, onChange }: {
  item: ModpackOption;
  disabled: boolean;
  onChange: (optionId: string, enabled: boolean) => void;
}) {
  const { t } = useTranslation();
  return (
    <label className={styles.choice}>
      <input type="checkbox" disabled={disabled} checked={item.enabled}
        onChange={(event) => onChange(item.optionId, event.currentTarget.checked)} />
      <span>
        {item.displayPath}
        {item.pendingEnabled === null ? null : (
          <small className={styles.pendingChoice}>
            {t(item.pendingEnabled ? "modpacks.pendingEnabled" : "modpacks.pendingDisabled")}
          </small>
        )}
      </span>
    </label>
  );
}

function RestrictedInstalledOptions({
  packId, generation, disabled, scope, publicLoaded, publicEmpty,
}: InstalledOptionsProps & { scope: RestrictedOptionsScope; publicLoaded: boolean; publicEmpty: boolean }) {
  const { t } = useTranslation();
  const { selectionRevision, signal } = scope;
  const mounted = useRef(false);
  const saving = useRef(false);
  const readRevision = useRef(0);
  const [pending, setPending] = useState(false);
  const [view, setView] = useState<ModpackInstanceOptions | null>(null);
  const [issue, setIssue] = useState<IpcError | null>(null);

  const read = useCallback(async () => {
    if (!mounted.current || signal.aborted) return;
    const request = ++readRevision.current;
    const current = () => mounted.current && !signal.aborted && request === readRevision.current;
    try {
      const next = await restrictedInstanceOptions(selectionRevision, packId);
      if (!current()) return;
      const matches = next.packId === packId && next.generation === generation;
      setView(matches ? next : null);
      setIssue(matches ? null : { code: "install_target_changed", params: {} });
    } catch (raw) {
      if (current()) {
        setView(null);
        setIssue(toLauncherError(raw).ipc);
      }
    }
  }, [generation, packId, selectionRevision, signal]);

  useEffect(() => {
    mounted.current = true;
    const clear = () => { setView(null); setIssue(null); setPending(false); };
    signal.addEventListener("abort", clear, { once: true });
    void Promise.resolve().then(read);
    return () => {
      mounted.current = false;
      readRevision.current += 1;
      signal.removeEventListener("abort", clear);
    };
  }, [read, signal]);

  async function toggle(optionId: string, enabled: boolean) {
    if (!mounted.current || signal.aborted || disabled || saving.current) return;
    saving.current = true;
    setPending(true);
    setIssue(null);
    try {
      await restrictedSetOptional(selectionRevision, packId, generation, optionId, enabled);
      await read();
    } catch (raw) {
      if (mounted.current && !signal.aborted) setIssue(toLauncherError(raw).ipc);
    } finally {
      saving.current = false;
      if (mounted.current && !signal.aborted) setPending(false);
    }
  }

  if (signal.aborted) return null;
  return (
    <>
      {issue ? <ErrorNotice error={issue} /> : null}
      {!view && !issue && publicLoaded ? <p role="status">{t("modpacks.optionsLoading")}</p> : null}
      {view?.items.length === 0 && publicEmpty ? <p>{t("catalog.noOptions")}</p> : null}
      {view?.items.map((item) => (
        <InstalledOption key={item.optionId} item={item} disabled={disabled || pending}
          onChange={(optionId, enabled) => void toggle(optionId, enabled)} />
      ))}
    </>
  );
}

function InstalledOptions({
  packId, generation, disabled, onChange, restrictedOptions,
}: InstalledOptionsProps & {
  onChange: (optionId: string, enabled: boolean) => void;
  restrictedOptions: RestrictedOptionsScope | null;
}) {
  const { t } = useTranslation();
  const heading = useId();
  const [view, setView] = useState<ModpackInstanceOptions | null>(null);
  const [issue, setIssue] = useState<IpcError | null>(null);
  useEffect(() => {
    let mounted = true;
    void modpackInstanceOptions(packId)
      .then((next) => {
        if (mounted && next.packId === packId && next.generation === generation) {
          setView(next);
          setIssue(null);
        }
      }).catch((raw: unknown) => {
        if (mounted) setIssue(toLauncherError(raw).ipc);
      });
    return () => { mounted = false; };
  }, [generation, packId]);

  const scope = restrictedOptions?.signal.aborted ? null : restrictedOptions;
  const scopeKey = scope && `${scope.epoch}:${scope.selectionRevision}:${scope.revision}`;
  return (
    <section className={styles.options} aria-labelledby={heading} aria-busy={disabled || (!view && !issue)}>
      <h3 id={heading}>{t("catalog.optionTitle")}</h3>
      {issue && <ErrorNotice error={issue} />}
      {!view && !issue ? <p role="status">{t("modpacks.optionsLoading")}</p> : null}
      {view?.items.length === 0 && scope === null ? <p>{t("catalog.noOptions")}</p> : null}
      {view?.items.map((item) => (
        <InstalledOption key={item.optionId} item={item} disabled={disabled} onChange={onChange} />
      ))}
      {scope ? (
        <RestrictedInstalledOptions key={scopeKey} packId={packId} generation={generation} scope={scope}
          disabled={disabled} publicLoaded={view !== null || issue !== null} publicEmpty={view?.items.length === 0} />
      ) : null}
    </section>
  );
}

export function InstanceControls({
  packId, name, instance, progress, target, localReady, onProgress, onRetained, restrictedOptions,
}: ControlsProps) {
  const { t } = useTranslation();
  const requesting = useRef(false);
  const [pending, setPending] = useState(false);
  const [issue, setIssue] = useState<IpcError | null>(null);
  const [optionsOpen, setOptionsOpen] = useState(false);
  const [removeGeneration, setRemoveGeneration] = useState<number | null>(null);
  const [compatibilityTarget, setCompatibilityTarget] = useState<Target | null>(null);
  const status = instance?.status ?? "absent";
  const installed = instance?.installedVersion ?? null;
  const generation = instance?.generation ?? null;
  const active = isActive(progress);
  const launch = useLaunch(packId, generation);
  const mutationLocked = active || pending;
  const locked = mutationLocked || launch.busy;
  const available = target !== null && localReady && (!instance
    || (instance.latestEligible && instance.advertisedVersion === target.version));
  const canInstall = available && status === "absent";
  const canUpdate = available && status === "complete" && installed !== target?.version;
  const canManageOptions = status === "complete" && generation !== null;
  const confirmation = progress?.state === "awaiting_confirmation" ? progress.confirmation : null;
  const lastIssue = issue ?? progress?.issue;
  const canRetryX64 = !locked && (canInstall || canUpdate || (available && status === "incomplete")) && lastIssue?.code === "install_java_unavailable"
    && lastIssue.params.compatibilityMode === "x64_emulation";
  const terminalRevision = progress && !active ? `${progress.operationId}:${progress.snapshotRevision}` : "";
  const optionsRevision = `${generation}:${terminalRevision}`;
  const gameVersion = installed ?? target?.version ?? null;

  async function run<T>(request: () => Promise<T>, accept: (result: T) => void) {
    if (requesting.current) return;
    requesting.current = true;
    setPending(true);
    setIssue(null);
    try {
      accept(await request());
    } catch (raw) {
      setIssue(toLauncherError(raw).ipc);
    } finally {
      requesting.current = false;
      setPending(false);
    }
  }

  function start(selected: Target, compatibilityMode?: CompatibilityMode) {
    const request = installed === null ? modpackInstall : modpackUpdate;
    return run(() => request(packId, selected.version, selected.revision, compatibilityMode), onProgress);
  }

  function answer(accepted: boolean) {
    if (progress && confirmation) {
      void run(() => modpackConfirmOverwrite(progress.operationId, confirmation.confirmationId, accepted), onProgress);
    }
  }

  return (
    <div className={styles.installation}>
      {localReady || instance ? (
        <div className={styles.instanceMeta}>
          <span>{t(`modpacks.status.${status}`, { version: installed })}</span>
          {canUpdate ? <span>{t("catalog.localState.update_available")}</span> : null}
          {gameVersion ? <GameReadiness packId={packId} version={gameVersion} /> : null}
        </div>
      ) : null}
      {generation !== null ? <LaunchControls launch={launch} mutationLocked={mutationLocked} /> : null}
      {progress ? <OperationProgress progress={progress} /> : null}
      {lastIssue ? <ErrorNotice error={lastIssue} /> : null}
      <div className={styles.instanceActions}>
        {target && !locked && (canInstall || canUpdate) && !canRetryX64 ? (
          <button className={styles.button} type="button" onClick={() => void start(target)}>
            {t(canInstall ? "modpacks.install" : "modpacks.update")}
          </button>
        ) : null}
        {canRetryX64 && target ? (
          <button className={styles.button} type="button" onClick={() => setCompatibilityTarget(target)}>
            {t("installation.compatibility.offer")}
          </button>
        ) : null}
        {active && progress ? (
          <button className={styles.button} type="button" disabled={pending || progress.state === "cancelling"}
            onClick={() => void run(() => modpackCancel(progress.operationId), onProgress)}>
            {t("modpacks.cancel")}
          </button>
        ) : null}
        {instance?.canResume && !locked ? (
          <button className={styles.button} type="button"
            onClick={() => void run(() => modpackResume(packId), onProgress)}>
            {t("modpacks.resume")}
          </button>
        ) : null}
        {instance?.canRepair && !locked ? (
          <button className={styles.button} type="button"
            onClick={() => void run(() => modpackRepair(packId), onProgress)}>
            {t("modpacks.repair")}
          </button>
        ) : null}
        {canManageOptions ? (
          <button className={styles.button} type="button" aria-expanded={optionsOpen}
            onClick={() => setOptionsOpen(!optionsOpen)}>{t("modpacks.options")}</button>
        ) : null}
        {instance?.canOpen ? (
          <button className={styles.button} type="button" disabled={pending}
            onClick={() => void run(() => modpackOpenFolder(packId), () => {})}>
            {t("modpacks.open")}
          </button>
        ) : null}
        {instance?.canRemove && generation !== null ? (
          <button className={styles.button} type="button" disabled={locked}
            onClick={() => setRemoveGeneration(generation)}>
            {t(status === "removing" ? "modpacks.removal.resume" : "modpacks.removal.action")}
          </button>
        ) : null}
      </div>
      {confirmation && progress && !pending ? (
        <ConfirmDialog key={confirmation.confirmationId}
          title={t("modpacks.overwrite.title")}
          confirmLabel={t("modpacks.overwrite.confirm")}
          cancelLabel={t("modpacks.overwrite.decline")}
          onConfirm={() => answer(true)} onCancel={() => answer(false)}>
          <p>{t("modpacks.overwrite.details")}</p>
          <ul>{confirmation.affectedPaths.map((path) => <li key={path}>{path}</li>)}</ul>
        </ConfirmDialog>
      ) : null}
      {canRetryX64 && compatibilityTarget && compatibilityTarget.version === target?.version
        && compatibilityTarget.revision === target.revision ? (
        <ConfirmDialog title={t("installation.compatibility.title")}
          confirmLabel={t("installation.compatibility.confirm")} cancelLabel={t("installation.compatibility.cancel")}
          onCancel={() => setCompatibilityTarget(null)}
          onConfirm={() => {
            setCompatibilityTarget(null);
            void start(compatibilityTarget, "x64_emulation");
          }}>{t("installation.compatibility.details")}</ConfirmDialog>
      ) : null}
      {instance?.canRemove && !locked && removeGeneration !== null && removeGeneration === generation ? (
        <ConfirmDialog title={t("modpacks.removal.title", { name })}
          confirmLabel={t("modpacks.removal.action")} cancelLabel={t("modpacks.removal.keep")}
          onCancel={() => setRemoveGeneration(null)}
          onConfirm={() => {
            setRemoveGeneration(null);
            void run(() => modpackDelete(packId, removeGeneration), onRetained);
          }}>{t("modpacks.removal.details")}</ConfirmDialog>
      ) : null}
      {optionsOpen && canManageOptions ? (
        <InstalledOptions key={optionsRevision} packId={packId} generation={generation}
          disabled={locked} restrictedOptions={restrictedOptions}
          onChange={(optionId, enabled) => {
            void run(() => modpackSetOptional(packId, generation, optionId, enabled), onProgress);
          }} />
      ) : null}
    </div>
  );
}

export function RetainedFolders({ folders }: { folders: ModpackRetainedFolder[] }) {
  const { t } = useTranslation();
  const heading = useId();
  const [issue, setIssue] = useState<IpcError | null>(null);
  if (folders.length === 0) return null;
  return (
    <section className={styles.localSection} aria-labelledby={heading}>
      <h2 id={heading}>{t("modpacks.retained.title")}</h2>
      {issue ? <ErrorNotice error={issue} /> : null}
      <ul className={styles.retainedFolders}>
        {folders.map(({ packId, retainedId }) => (
          <li key={retainedId}>
            <button className={styles.button} type="button" onClick={() => {
              setIssue(null);
              void modpackOpenFolder(null, retainedId)
                .catch((raw: unknown) => setIssue(toLauncherError(raw).ipc));
            }}>{t("modpacks.retained.open", { packId })}</button>
          </li>
        ))}
      </ul>
    </section>
  );
}
