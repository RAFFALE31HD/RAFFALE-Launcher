import { useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { ConfirmDialog } from "../components/ConfirmDialog";
import { ErrorNotice } from "../components/ErrorNotice";
import { catalogCover, catalogGet, catalogPackOptions, catalogRefresh, catalogSetOptional, gameInstallCancel, gameInstallGet, gameInstallRepair, gameInstallResume, gameInstallStart } from "../ipc/commands";
import { toLauncherError } from "../ipc/errors";
import { onCatalogChanged, onCatalogProgress, onGameInstallChanged, onGameInstallProgress } from "../ipc/events";
import type { CatalogProgress } from "../ipc/generated/CatalogProgress";
import type { CatalogView } from "../ipc/generated/CatalogView";
import type { InstallProgress } from "../ipc/generated/InstallProgress";
import type { InstallView } from "../ipc/generated/InstallView";
import type { IpcError } from "../ipc/generated/IpcError";
import type { PackCard } from "../ipc/generated/PackCard";
import type { PackOptionsView } from "../ipc/generated/PackOptionsView";
import styles from "./Modpacks.module.css";
import page from "./Page.module.css";

const DECORATIVE_ALT = "";
const LOADER_NAMES: Readonly<Record<string, string>> = {
  fabric: "Fabric",
  forge: "Forge",
  neoforge: "NeoForge",
  quilt: "Quilt",
};

function encodePng(bytes: Uint8Array): string {
  const chunks: string[] = [];
  for (let offset = 0; offset < bytes.length; offset += 8192) {
    chunks.push(String.fromCharCode(...bytes.subarray(offset, offset + 8192)));
  }
  return `data:image/png;base64,${btoa(chunks.join(""))}`;
}

function Cover({ card, revision }: { card: PackCard; revision: number }) {
  const [image, setImage] = useState<string | null>(null);
  const { id, hasCover } = card;
  useEffect(() => {
    if (!hasCover) return undefined;
    let current = true;
    void catalogCover(id, revision).then((buffer) => {
      if (current && buffer.byteLength > 0) setImage(encodePng(new Uint8Array(buffer)));
    }).catch(() => {});
    return () => { current = false; };
  }, [hasCover, id, revision]);

  return image === null
    ? <div className={styles.coverPlaceholder} aria-hidden />
    : <img className={styles.cover} src={image} alt={DECORATIVE_ALT} />;
}

function PackOptions({ id, revision }: { id: string; revision: number }) {
  const { t } = useTranslation();
  const heading = useId();
  const [view, setView] = useState<PackOptionsView | null>(null);
  const [error, setError] = useState<IpcError | null>(null);
  const [saving, setSaving] = useState(false);

  const accept = useCallback((next: PackOptionsView) => {
    if (next.packId !== id || next.publicationRevision !== revision) return;
    setView((previous) => previous && previous.snapshotRevision > next.snapshotRevision ? previous : next);
  }, [id, revision]);

  useEffect(() => {
    let mounted = true;
    void catalogPackOptions(id, revision)
      .then((result) => { if (mounted) accept(result); })
      .catch((raw: unknown) => { if (mounted) setError(toLauncherError(raw).ipc); });
    return () => { mounted = false; };
  }, [accept, id, revision]);

  const toggle = async (itemId: string, enabled: boolean) => {
    setSaving(true);
    setError(null);
    try {
      accept(await catalogSetOptional(id, revision, itemId, enabled));
    } catch (raw) {
      setError(toLauncherError(raw).ipc);
    } finally {
      setSaving(false);
    }
  };

  return (
    <section className={styles.options} aria-labelledby={heading} aria-busy={saving || (view === null && error === null)}>
      <h3 id={heading}>{t("catalog.optionTitle")}</h3>
      {error === null ? null : <ErrorNotice error={error} />}
      {view === null && error === null ? <p role="status">{t("catalog.optionsLoading")}</p> : null}
      {view?.items.length === 0 ? <p>{t("catalog.noOptions")}</p> : null}
      {view?.items.map((item) => (
        <label className={styles.choice} key={item.itemId}>
          <input type="checkbox" disabled={saving} checked={item.enabled}
            onChange={(event) => void toggle(item.itemId, event.currentTarget.checked)}
          />
          <span>{item.displayPath}</span>
        </label>
      ))}
    </section>
  );
}


function isActive(progress: InstallProgress | null): boolean {
  return progress?.state === "running" || progress?.state === "cancelling";
}

function InstallControls({ packId, packVersion, revision }: { packId: string; packVersion: string; revision: number }) {
  const { t, i18n } = useTranslation();
  const [snapshot, setSnapshot] = useState<InstallView | null>(null);
  const [progress, setProgress] = useState<InstallProgress | null>(null);
  const [requesting, setRequesting] = useState(false);
  const [error, setError] = useState<IpcError | null>(null);
  const [confirmX64, setConfirmX64] = useState(false);
  const accept = useCallback((next: InstallProgress) => {
    if (next.packId !== packId) return;
    setProgress((current) => {
      if (current === null || current.operationId < next.operationId) return next;
      if (current.operationId === next.operationId && current.snapshotRevision <= next.snapshotRevision) return next;
      return current;
    });
  }, [packId]);

  useEffect(() => {
    let mounted = true;
    const stop: (() => void)[] = [];
    const read = async () => {
      const next = await gameInstallGet(packId);
      if (mounted && next) {
        setSnapshot(next);
        if (next.operation !== null) accept(next.operation);
      }
    };
    const report = (raw: unknown) => {
      if (mounted) setError(toLauncherError(raw).ipc);
    };
    const keep = (unlisten: () => void) => {
      if (mounted) stop.push(unlisten);
      else unlisten();
    };
    void Promise.all([
      onGameInstallProgress((next) => { if (mounted) accept(next); }).then(keep),
      onGameInstallChanged((next) => {
        if (!mounted || next.packId !== packId) return;
        accept(next);
        void read().catch(report);
      }).then(keep),
    ]).then(read).catch(report);
    return () => {
      mounted = false;
      stop.forEach((unlisten) => unlisten());
    };
  }, [accept, packId]);

  const act = async (request: () => Promise<InstallProgress>) => {
    setRequesting(true);
    setError(null);
    try {
      accept(await request());
    } catch (raw) {
      setError(toLauncherError(raw).ipc);
    } finally {
      setRequesting(false);
    }
  };

  const active = isActive(progress);
  const matchesRelease = snapshot?.packVersion === packVersion;
  const ready = matchesRelease && snapshot?.readiness === "ready";
  const needsRepair = matchesRelease && snapshot?.readiness === "needs_repair";
  const incomplete = matchesRelease && snapshot?.readiness === "incomplete";
  const issue = error ?? progress?.issue ?? null;
  const canRetryX64 = !active && issue?.code === "install_java_unavailable"
    && issue.params.compatibilityMode === "x64_emulation";
  const speed = progress === null ? null : new Intl.NumberFormat(i18n.language, { maximumFractionDigits: 2 })
    .format(progress.bytesPerSecond / 1_000_000);

  return (
    <div className={styles.installation}>
      {ready ? <span>{t("installation.ready")}</span> : null}
      {needsRepair ? <span>{t("installation.needsRepair")}</span> : null}
      {active && progress !== null ? (
        <>
          <p role="status">{progress.state === "cancelling" ? t("installation.cancelling") : t(`installation.phase.${progress.phase}`)}</p>
          <p>
            {progress.totalFiles === null ? t("installation.fileCount", { completed: progress.completedFiles })
              : t("installation.fileProgress", { completed: progress.completedFiles, total: progress.totalFiles })}
            {progress.phase === "downloading" ? <span className={styles.installSpeed}>{t("installation.speed", { rate: speed })}</span> : null}
          </p>
          <progress aria-label={t("installation.fileCount", { completed: progress.completedFiles })}
            value={progress.totalBytes === null || progress.totalBytes === 0 ? undefined : progress.completedBytes}
            max={progress.totalBytes ?? undefined} />
          <button className={styles.button} type="button" disabled={requesting || progress.state === "cancelling"}
            onClick={() => void act(() => gameInstallCancel(progress.operationId))}>
            {t("installation.cancel")}
          </button>
        </>
      ) : null}
      {progress?.state === "cancelled" ? <p role="status">{t("installation.cancelled")}</p> : null}
      {issue !== null ? <ErrorNotice error={issue} /> : null}
      {canRetryX64 ? (
        confirmX64 ? (
          <ConfirmDialog
            title={t("installation.compatibility.title")}
            confirmLabel={t("installation.compatibility.confirm")}
            cancelLabel={t("installation.compatibility.cancel")}
            onCancel={() => setConfirmX64(false)}
            onConfirm={() => {
              setConfirmX64(false);
              void act(() => gameInstallStart(packId, packVersion, revision, "x64_emulation"));
            }}
          >
            {t("installation.compatibility.details")}
          </ConfirmDialog>
        ) : (
          <button className={styles.button} type="button" disabled={requesting}
            onClick={() => setConfirmX64(true)}>{t("installation.compatibility.offer")}</button>
        )
      ) : null}
      {active || ready || needsRepair || incomplete || canRetryX64 ? null : (
        <button className={styles.button} type="button" disabled={requesting}
          onClick={() => void act(() => gameInstallStart(packId, packVersion, revision))}>
          {t("installation.prepare")}
        </button>
      )}
      {!active && incomplete ? (
        <button className={styles.button} type="button" disabled={requesting}
          onClick={() => void act(() => gameInstallResume(packId))}>{t("installation.resume")}</button>
      ) : null}
      {!active && (ready || needsRepair) ? (
        <button className={styles.button} type="button" disabled={requesting}
          onClick={() => void act(() => gameInstallRepair(packId))}>
          {needsRepair ? t("installation.repair") : t("installation.verify")}
        </button>
      ) : null}
    </div>
  );
}

export function Modpacks() {
  const { t } = useTranslation();
  const [view, setView] = useState<CatalogView | null>(null);
  const [failure, setFailure] = useState<IpcError | null>(null);
  const [working, setWorking] = useState(false);
  const [progress, setProgress] = useState<CatalogProgress | null>(null);
  const [selection, setSelection] = useState<{ id: string; revision: number } | null>(null);
  const floor = useRef(0);

  const accept = useCallback((next: CatalogView) => {
    if (next.snapshotRevision < floor.current) return;
    floor.current = next.snapshotRevision;
    setView(next);
    setFailure(null);
  }, []);

  useEffect(() => {
    let mounted = true;
    const stops: (() => void)[] = [];
    const keep = (stop: () => void) => {
      if (mounted) stops.push(stop);
      else stop();
    };
    const report = (raw: unknown) => { if (mounted) setFailure(toLauncherError(raw).ipc); };
    const apply = (next: CatalogView) => { if (mounted) accept(next); };
    void Promise.all([
      onCatalogChanged(({ snapshotRevision }) => {
        if (mounted && snapshotRevision >= floor.current) {
          floor.current = snapshotRevision;
          void catalogGet().then(apply).catch(report);
        }
      }).then(keep),
      onCatalogProgress((event) => {
        if (mounted && event.operation === "refresh" && event.snapshotRevision >= floor.current) {
          setProgress(event);
        }
      }).then(keep),
    ]).then(async () => {
      if (!mounted) return;
      apply(await catalogGet());
      if (mounted) {
        setWorking(true);
        try { apply(await catalogRefresh()); }
        finally { if (mounted) setWorking(false); }
      }
    }).catch(report);
    return () => {
      mounted = false;
      stops.forEach((stop) => stop());
    };
  }, [accept]);

  const refresh = async () => {
    setWorking(true);
    setFailure(null);
    try { accept(await catalogRefresh()); }
    catch (raw) { setFailure(toLauncherError(raw).ipc); }
    finally { setWorking(false); }
  };

  const publication = view?.publicationRevision ?? null;
  const issue = failure ?? view?.issue ?? null;
  const busy = working || view?.refreshing === true;
  return (
    <section className={page.page}>
      <header className={styles.heading}>
        <h1 className={page.title}>{t("nav.modpacks")}</h1>
        <button className={styles.button} type="button" disabled={busy} onClick={() => void refresh()}>
          {issue === null ? t("catalog.refresh") : t("catalog.retry")}
        </button>
      </header>
      {view?.freshness === "cached" ? <p role="status">{t("catalog.cached")}</p> : null}
      {issue === null ? null : <ErrorNotice error={issue} />}
      {busy || (view === null && issue === null) ? (
        <p role="status">{progress && progress.step !== "finished" ? t(`catalog.progress.${progress.step}`) : t("catalog.loading")}</p>
      ) : null}
      {publication !== null && view?.cards.length === 0 ? <p>{t("catalog.empty")}</p> : null}
      {view !== null && publication !== null ? (
        <div className={styles.cards}>
          {view.cards.map((card) => {
            const open = selection?.id === card.id && selection.revision === publication;
            return (
              <article key={card.id} className={styles.card}>
                <Cover key={publication} card={card} revision={publication} />
                <div className={styles.cardBody}>
                  <h2>{card.name}</h2>
                  <p>{card.description}</p>
                  <div className={styles.meta}>
                    <span>{t("catalog.gameVersion", { version: card.minecraftVersion })}</span>
                    <span>{LOADER_NAMES[card.loader] ?? card.loader}</span>
                  </div>
                  <div className={styles.actions}>
                    <span>{t(`catalog.localState.${card.localState}`)}</span>
                    <button className={styles.button} type="button" aria-expanded={open}
                      onClick={() => setSelection(open ? null : { id: card.id, revision: publication })}>
                      {t("catalog.options")}
                    </button>
                  </div>
                  <InstallControls key={card.currentVersion} packId={card.id} packVersion={card.currentVersion} revision={publication} />
                  {open ? <PackOptions key={publication} id={card.id} revision={publication} /> : null}
                </div>
              </article>
            );
          })}
        </div>
      ) : null}
    </section>
  );
}
