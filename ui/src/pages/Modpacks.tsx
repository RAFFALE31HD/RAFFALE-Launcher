import { type ReactNode, useCallback, useEffect, useId, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { ErrorNotice } from "../components/ErrorNotice";
import {
  catalogCover, catalogGet, catalogPackOptions, catalogRefresh, catalogSetOptional, restrictedCatalogCover,
} from "../ipc/commands";
import { toLauncherError } from "../ipc/errors";
import { onCatalogChanged, onCatalogProgress } from "../ipc/events";
import type { CatalogProgress } from "../ipc/generated/CatalogProgress";
import type { CatalogView } from "../ipc/generated/CatalogView";
import type { IpcError } from "../ipc/generated/IpcError";
import type { ModpackRetainedFolder } from "../ipc/generated/ModpackRetainedFolder";
import type { PackCard } from "../ipc/generated/PackCard";
import type { PackOptionsView } from "../ipc/generated/PackOptionsView";
import { InstanceControls, RetainedFolders, isActive, useModpackInstances } from "./Modpacks.instances";
import { RestrictedControls, useRestrictedCatalog } from "./Modpacks.restricted";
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

function Cover({ card, revision, signal, selectionRevision }: { card: PackCard; revision: number; signal?: AbortSignal; selectionRevision?: number }) {
  const [image, setImage] = useState<string | null>(null);
  const { id, hasCover } = card;
  useEffect(() => {
    if (!hasCover || signal?.aborted) return undefined;
    let current = true;
    const request = selectionRevision === undefined ? catalogCover(id, revision)
      : restrictedCatalogCover(selectionRevision, id, revision);
    void request.then((buffer) => {
      if (current && !signal?.aborted && buffer.byteLength > 0) setImage(encodePng(new Uint8Array(buffer)));
    }).catch(() => {});
    return () => { current = false; };
  }, [hasCover, id, revision, signal, selectionRevision]);

  return image === null
    ? <div className={styles.coverPlaceholder} aria-hidden />
    : <img className={styles.cover} src={image} alt={DECORATIVE_ALT} />;
}

function CatalogCard({ card, cover, children, showDetails = true }: {
  card: PackCard; cover: ReactNode; children: ReactNode; showDetails?: boolean;
}) {
  const { t } = useTranslation();
  return (
    <article className={styles.card} aria-label={card.name}>
      {cover}
      <div className={styles.cardBody}>
        <h2>{card.name}</h2>
        {showDetails ? (
          <>
            <p>{card.description}</p>
            <div className={styles.meta}>
              <span>{t("catalog.gameVersion", { version: card.minecraftVersion })}</span>
              <span>{LOADER_NAMES[card.loader] ?? card.loader}</span>
            </div>
          </>
        ) : null}
        {children}
      </div>
    </article>
  );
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


export function Modpacks() {
  const { t } = useTranslation();
  const [view, setView] = useState<CatalogView | null>(null);
  const [failure, setFailure] = useState<IpcError | null>(null);
  const [working, setWorking] = useState(false);
  const [progress, setProgress] = useState<CatalogProgress | null>(null);
  const [selection, setSelection] = useState<{ id: string; revision: number } | null>(null);
  const floor = useRef(0);
  const { view: restricted, issue: restrictedIssue, reload: reloadRestricted } = useRestrictedCatalog();
  const { view: local, issue: localIssue, operations, refresh: refreshInstances, accept: acceptOperation } = useModpackInstances();
  const [retained, setRetained] = useState<ModpackRetainedFolder[]>([]);
  const rememberRetained = useCallback((folder: ModpackRetainedFolder) => {
    setRetained((previous) => [...previous.filter(({ retainedId }) => retainedId !== folder.retainedId), folder]);
    void refreshInstances();
  }, [refreshInstances]);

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
          void refreshInstances();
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
        try {
          apply(await catalogRefresh());
          if (mounted) void refreshInstances();
        }
        finally { if (mounted) setWorking(false); }
      }
    }).catch(report);
    return () => {
      mounted = false;
      stops.forEach((stop) => stop());
    };
  }, [accept, refreshInstances]);

  const refresh = async () => {
    setWorking(true);
    setFailure(null);
    void reloadRestricted();
    try {
      accept(await catalogRefresh());
      void refreshInstances();
    }
    catch (raw) { setFailure(toLauncherError(raw).ipc); }
    finally { setWorking(false); }
  };

  const publication = view?.publicationRevision ?? null;
  const issue = failure ?? view?.issue ?? null;
  const busy = working || view?.refreshing === true;
  const byPack = new Map(local?.instances.map((instance) => [instance.packId, instance]));
  const advertised = new Set(view?.cards.map(({ id }) => id));
  const restrictedCards = restricted?.catalog.cards.filter(({ card }) => !advertised.has(card.id)) ?? [];
  const restrictedOptions = restricted && {
    selectionRevision: restricted.catalog.selectionRevision, revision: restricted.catalog.revision,
    epoch: restricted.epoch, signal: restricted.signal,
  };
  const withdrawn = local?.instances.filter(({ packId, status }) => (
    !advertised.has(packId) && (status !== "absent" || isActive(operations.get(packId)))
  )) ?? [];
  const retainedFolders = Array.from(new Map(
    [...retained, ...local?.retainedFolders ?? []].map((folder) => [folder.retainedId, folder]),
  ).values());
  return (
    <section className={page.page}>
      <header className={styles.heading}>
        <h1 className={page.title}>{t("nav.modpacks")}</h1>
        <button className={styles.button} type="button" disabled={busy} onClick={() => void refresh()}>
          {issue === null && restrictedIssue === null ? t("catalog.refresh") : t("catalog.retry")}
        </button>
      </header>
      {view?.freshness === "cached" ? <p role="status">{t("catalog.cached")}</p> : null}
      {issue === null ? null : <ErrorNotice error={issue} />}
      {restrictedIssue === null ? null : <ErrorNotice error={restrictedIssue} />}
      {localIssue === null ? null : (
        <div className={styles.installation}>
          <ErrorNotice error={localIssue} />
          <button className={styles.button} type="button" onClick={() => void refreshInstances()}>
            {t("modpacks.retryLocal")}
          </button>
        </div>
      )}
      {busy || (view === null && issue === null) ? (
        <p role="status">{progress && progress.step !== "finished" ? t(`catalog.progress.${progress.step}`) : t("catalog.loading")}</p>
      ) : null}
      {publication !== null && view?.cards.length === 0 && restrictedCards.length === 0 ? <p>{t("catalog.empty")}</p> : null}
      {(view !== null && publication !== null) || restrictedCards.length > 0 ? (
        <div className={styles.cards}>
          {publication === null ? null : view?.cards.map((card) => {
            const instance = byPack.get(card.id);
            const operation = operations.get(card.id);
            const hasInstallOptions = !isActive(operation) && (!instance || instance.status === "absent");
            const open = hasInstallOptions && selection?.id === card.id && selection.revision === publication;
            return (
              <CatalogCard key={card.id} card={card} cover={<Cover key={publication} card={card} revision={publication} />}>
                {local === null ? <p>{t(`catalog.localState.${card.localState}`)}</p> : null}
                <InstanceControls packId={card.id} name={card.name} instance={instance} progress={operation}
                  target={{ version: card.currentVersion, revision: publication }} localReady={local !== null}
                    onProgress={acceptOperation} onRetained={rememberRetained} restrictedOptions={restrictedOptions} />
                {hasInstallOptions ? (
                  <button className={styles.button} type="button" aria-expanded={open}
                    onClick={() => setSelection(open ? null : { id: card.id, revision: publication })}>
                    {t("catalog.options")}
                  </button>
                ) : null}
                {open ? <PackOptions key={publication} id={card.id} revision={publication} /> : null}
              </CatalogCard>
            );
          })}
          {restricted ? restrictedCards.map((entry) => {
            const { advertised: showDetails, card, installed, installedStatus } = entry;
            const { selectionRevision, revision } = restricted.catalog;
            const cardKey = `${restricted.epoch}:${selectionRevision}:${card.id}`;
            const coverKey = `${revision}:${card.currentVersion}:${card.hasCover}`;
            const controlsKey = `${card.currentVersion}:${installed?.dataRootRevision}:${installed?.generation}:${showDetails}:${installedStatus}`;
            return (
              <CatalogCard key={cardKey} card={card} showDetails={showDetails}
                cover={showDetails ? (
                  <Cover key={coverKey} card={card} revision={revision} selectionRevision={selectionRevision} signal={restricted.signal} />
                ) : null}>
                <RestrictedControls key={controlsKey}
                  entry={entry} selectionRevision={selectionRevision} revision={revision} signal={restricted.signal} reload={reloadRestricted} />
              </CatalogCard>
            );
          }) : null}
        </div>
      ) : null}
      {withdrawn.length > 0 ? (
        <section className={styles.localSection}>
          <h2>{t("modpacks.localTitle")}</h2>
          <div className={styles.cards}>
            {withdrawn.map((instance) => (
              <article key={instance.packId} className={styles.card} aria-label={instance.packId}>
                <div className={styles.cardBody}>
                  <h3>{instance.packId}</h3>
                  {publication !== null ? <p>{t("modpacks.withdrawn")}</p> : null}
                  <InstanceControls packId={instance.packId} name={instance.packId} instance={instance}
                    progress={operations.get(instance.packId)} target={null} localReady
                    onProgress={acceptOperation} onRetained={rememberRetained} restrictedOptions={restrictedOptions} />
                </div>
              </article>
            ))}
          </div>
        </section>
      ) : null}
      <RetainedFolders folders={retainedFolders} />
    </section>
  );
}
