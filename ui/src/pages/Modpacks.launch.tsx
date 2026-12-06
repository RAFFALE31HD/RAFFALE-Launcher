import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";

import { ErrorNotice } from "../components/ErrorNotice";
import { GameConsole } from "../components/GameConsole";
import { gameLaunchGet, gameLaunchSetInstanceMemory, gameLaunchStart } from "../ipc/commands";
import { toLauncherError } from "../ipc/errors";
import { onAccountsChanged, onCatalogChanged, onDataDirRecovered, onGameInstallChanged, onGameLaunchChanged, onGameLaunchConsoleChanged } from "../ipc/events";
import type { ConsoleChanged } from "../ipc/generated/ConsoleChanged";
import type { InstanceMemoryView } from "../ipc/generated/InstanceMemoryView";
import type { InstanceSelector } from "../ipc/generated/InstanceSelector";
import type { IpcError } from "../ipc/generated/IpcError";
import type { LaunchView } from "../ipc/generated/LaunchView";
import type { SessionSnapshot } from "../ipc/generated/SessionSnapshot";
import styles from "./Modpacks.module.css";

function sameInstance(left: InstanceSelector | null, right: InstanceSelector) {
  return left?.packId === right.packId && left.dataRootRevision === right.dataRootRevision
    && left.generation === right.generation;
}

function sameSession(left: SessionSnapshot | null, right: Pick<SessionSnapshot, "packId" | "dataRootRevision" | "sessionId">) {
  return left?.packId === right.packId && left.dataRootRevision === right.dataRootRevision
    && left.sessionId === right.sessionId;
}

function launchBusy(session: SessionSnapshot | null | undefined) {
  return session != null && session.stage !== "start_failed" && session.stage !== "exited_normally"
    && session.stage !== "crashed";
}

type LaunchState = {
  view: LaunchView | null;
  issue: IpcError | null;
  refreshing: boolean;
  pending: "play" | "memory" | null;
  consoleSequence: number;
};
const initialState: LaunchState = { view: null, issue: null, refreshing: true, pending: null, consoleSequence: 0 };

type LaunchActions = {
  refresh: () => void;
  play: () => Promise<void>;
  saveMemory: (mib: number | null) => Promise<void>;
};

export function useLaunch(packId: string, generation: number | null) {
  const actions = useRef<LaunchActions | null>(null);
  const [stored, setState] = useState<{ packId: string; generation: number; state: LaunchState } | null>(null);
  const state = stored?.packId === packId && stored.generation === generation ? stored.state : initialState;

  useEffect(() => {
    if (generation === null) return undefined;
    const currentGeneration = generation;

    let current = initialState;
    let mounted = true;
    let subscribed = false;
    let reading = false;
    let requested = 0;
    let queuedSession: SessionSnapshot | null = null;
    let queuedConsole: ConsoleChanged | null = null;
    let pendingRequest: object | null = null;
    const stops: (() => void)[] = [];

    function update(next: Partial<LaunchState>) {
      current = { ...current, ...next };
      setState({ packId, generation: currentGeneration, state: current });
    }

    function acceptView(next: LaunchView) {
      if (next.packId !== packId) return;
      const previous = current.view;
      const session = next.latestSession;
      let adopted = session?.packId === packId && session.dataRootRevision === next.dataRootRevision ? session : null;
      for (const candidate of [previous?.latestSession, queuedSession]) {
        if (adopted && candidate && sameSession(candidate, adopted) && candidate.revision > adopted.revision) {
          adopted = candidate;
        }
      }
      queuedSession = null;
      let consoleSequence = adopted && previous && sameSession(previous.latestSession, adopted)
        ? current.consoleSequence : 0;
      if (queuedConsole && sameSession(adopted, queuedConsole)) {
        consoleSequence = Math.max(consoleSequence, queuedConsole.latestSequence);
      }
      queuedConsole = null;
      const selector = next.instanceSelector;
      const instance = selector?.packId === packId && selector.dataRootRevision === next.dataRootRevision
        && selector.generation === generation ? selector : null;
      const play = next.playSelector;
      const rootChanged = previous !== null && previous.dataRootRevision !== next.dataRootRevision;
      if (rootChanged) pendingRequest = null;
      update({
        consoleSequence,
        view: {
          ...next, instanceSelector: instance, latestSession: adopted,
          playSelector: instance && play && sameInstance(play.instance, instance) ? play : null,
          memory: instance ? next.memory : null,
        },
        ...(rootChanged ? { pending: null, issue: null } : {}),
      });
    }

    function consoleChanged(next: ConsoleChanged) {
      const view = current.view;
      if (!mounted || next.packId !== packId || (view && next.dataRootRevision !== view.dataRootRevision)) return;
      if (view && sameSession(view.latestSession, next)) {
        if (next.latestSequence > current.consoleSequence) update({ consoleSequence: next.latestSequence });
        return;
      }
      const previous = queuedConsole;
      if (previous?.sessionId === next.sessionId && previous.dataRootRevision === next.dataRootRevision) {
        if (previous.latestSequence < next.latestSequence) queuedConsole = next;
        return;
      }
      queuedConsole = next;
      refresh();
    }

    async function read() {
      if (!mounted || !subscribed || reading) return;
      reading = true;
      const revision = requested;
      try {
        const next = await gameLaunchGet(packId);
        if (mounted && revision === requested && next) acceptView(next);
      } catch (raw) {
        if (mounted && revision === requested) {
          update({ view: null, issue: toLauncherError(raw).ipc });
        }
      } finally {
        reading = false;
        if (mounted) {
          if (revision !== requested) void read();
          else update({ refreshing: false });
        }
      }
    }

    function refresh() {
      if (!mounted) return;
      requested += 1;
      update({ refreshing: true });
      void read();
    }

    function changed(next: SessionSnapshot) {
      const view = current.view;
      if (!mounted || next.packId !== packId || (view && next.dataRootRevision !== view.dataRootRevision)) return;
      if (!view || !sameSession(view.latestSession, next)) {
        const buffered = queuedSession;
        if (!buffered || !sameSession(buffered, next)) {
          queuedSession = next;
          refresh();
        } else if (next.revision > buffered.revision) {
          queuedSession = next;
        }
        return;
      }
      if (!view.latestSession || next.revision <= view.latestSession.revision) return;
      update({ view: { ...view, latestSession: next } });
      if (launchBusy(view.latestSession) && !launchBusy(next)) refresh();
    }

    function canRequest() {
      return mounted && !current.refreshing && !current.pending && !launchBusy(current.view?.latestSession);
    }

    async function request(kind: NonNullable<LaunchState["pending"]>, invoke: () => Promise<unknown>) {
      const token = {};
      pendingRequest = token;
      update({ pending: kind, issue: null });
      try {
        await invoke();
      } catch (raw) {
        if (mounted && pendingRequest === token) update({ issue: toLauncherError(raw).ipc });
      } finally {
        if (mounted && pendingRequest === token) {
          pendingRequest = null;
          // Adopt session identity and selectors only from the authoritative read.
          refresh();
          update({ pending: null });
        }
      }
    }

    actions.current = {
      refresh: () => {
        update({ issue: null });
        resume();
      },
      play: async () => {
        const view = current.view;
        if (canRequest() && view?.availability.status === "available" && view.playSelector) {
          const selection = view.playSelector;
          await request("play", () => gameLaunchStart(selection));
        }
      },
      saveMemory: async (mib) => {
        const selection = current.view?.instanceSelector;
        if (canRequest() && selection) {
          await request("memory", () => gameLaunchSetInstanceMemory(selection, mib));
        }
      },
    };

    function recover() {
      if (document.visibilityState !== "hidden") refresh();
    }

    function subscribe() {
      void Promise.allSettled([
        onGameLaunchChanged(changed),
        onGameLaunchConsoleChanged(consoleChanged),
        onCatalogChanged(() => refresh()),
        onAccountsChanged(refresh),
        onGameInstallChanged((change) => { if (change.packId === packId) refresh(); }),
        onDataDirRecovered(refresh),
      ].map(async (registration) => {
        const stop = await registration;
        if (mounted) stops.push(stop);
        else stop();
      })).then((registrations) => {
        if (!mounted) return;
        const failure = registrations.find((result) => result.status === "rejected");
        if (failure?.status === "rejected") {
          stops.splice(0).forEach((stop) => stop());
          update({ issue: toLauncherError(failure.reason).ipc, refreshing: false });
          return;
        }
        subscribed = true;
        refresh();
      });
    }

    function resume() {
      if (!subscribed) {
        if (!current.refreshing) {
          update({ issue: null, refreshing: true });
          subscribe();
        }
        return;
      }
      recover();
    }

    window.addEventListener("focus", resume);
    document.addEventListener("visibilitychange", resume);
    subscribe();
    return () => {
      mounted = false;
      actions.current = null;
      window.removeEventListener("focus", resume);
      document.removeEventListener("visibilitychange", resume);
      stops.forEach((stop) => stop());
    };
  }, [generation, packId]);

  return {
    ...state,
    busy: state.pending === "play" || launchBusy(state.view?.latestSession),
    actions,
  };
}

function InstanceMemory({ memory, disabled, save }: {
  memory: InstanceMemoryView;
  disabled: boolean;
  save: (mib: number | null) => void;
}) {
  const { t } = useTranslation();
  const [value, setValue] = useState(String(memory.instanceMaxMib ?? memory.effectiveMaxMib));
  const mib = Number(value);
  const { minMib, maxMib, stepMib } = memory.bounds;
  const valid = value !== "" && Number.isInteger(mib) && mib >= minMib && mib <= maxMib
    && (mib - minMib) % stepMib === 0;

  return (
    <form className={styles.launchMemory} onSubmit={(event) => {
      event.preventDefault();
      if (!disabled && valid) save(mib);
    }}>
      <p>{t("launch.memory.current", { effective: memory.effectiveMaxMib, global: memory.globalMaxMib })}</p>
      <div className={styles.instanceActions}>
        <label className={styles.launchMemoryField}>
          {t("launch.memory.label")}
          <input type="number" value={value} min={minMib} max={maxMib} step={stepMib} disabled={disabled}
            onChange={(event) => setValue(event.currentTarget.value)} />
        </label>
        <button className={styles.button} type="submit" disabled={disabled || !valid || mib === memory.instanceMaxMib}>
          {t("launch.memory.save")}
        </button>
        {memory.instanceMaxMib === null ? null : (
          <button className={styles.button} type="button" disabled={disabled} onClick={() => save(null)}>
            {t("launch.memory.clear")}
          </button>
        )}
      </div>
    </form>
  );
}

export function LaunchControls({ launch, mutationLocked }: {
  launch: ReturnType<typeof useLaunch>;
  mutationLocked: boolean;
}) {
  const { t } = useTranslation();
  const { actions, busy, issue, pending, refreshing, view } = launch;
  const session = view?.latestSession;
  const block = view?.availability.status === "blocked" && !(busy && view.availability.issue.code === "launch_busy")
    ? view.availability.issue : null;
  const problem = issue ?? session?.issue ?? block;
  const disabled = mutationLocked || busy || pending !== null || refreshing;

  if (!view && !problem && !refreshing) return null;

  return (
    <div className={styles.launch}>
      <div className={styles.instanceActions}>
        <button className={styles.button} type="button"
          disabled={disabled || view?.availability.status !== "available" || !view.playSelector}
          onClick={() => void actions.current?.play()}>
          {t("launch.play")}
        </button>
        {issue && !refreshing && !busy ? (
          <button className={styles.button} type="button" onClick={() => actions.current?.refresh()}>
            {t("launch.refresh")}
          </button>
        ) : null}
      </div>
      {busy && !launchBusy(session) ? <p role="status">{t("launch.pending")}</p>
        : session ? <p role="status">{t(`launch.stage.${session.stage}`)}</p> : null}
      {problem ? <ErrorNotice error={problem} /> : null}
      {session && (session.stage === "running" || session.stage === "crashed" || session.stage === "exited_normally") ? (
        <GameConsole key={JSON.stringify([session.dataRootRevision, session.sessionId])}
          snapshot={session} sequence={launch.consoleSequence} />
      ) : null}
      {view?.memory ? (
        <InstanceMemory key={JSON.stringify([view.instanceSelector, view.memory])}
          memory={view.memory} disabled={disabled} save={(mib) => void actions.current?.saveMemory(mib)} />
      ) : null}
    </div>
  );
}
