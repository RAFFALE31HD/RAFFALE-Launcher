import { useCallback, useEffect, useState } from "react";
import { useTranslation } from "react-i18next";

import { ErrorNotice } from "../components/ErrorNotice";
import {
  accountsAdd,
  accountsAttempt,
  accountsAvatar,
  accountsCancel,
  accountsList,
  accountsRemove,
  accountsRetry,
  accountsSelect,
  accountsUseDeviceCode,
} from "../ipc/commands";
import { toLauncherError } from "../ipc/errors";
import { onAccountAttemptChanged, onAccountOperationProgress, onAccountsChanged } from "../ipc/events";
import type { AccountProgress } from "../ipc/generated/AccountProgress";
import type { AccountSummary } from "../ipc/generated/AccountSummary";
import type { AccountsView } from "../ipc/generated/AccountsView";
import type { AttemptPhase } from "../ipc/generated/AttemptPhase";
import type { CurrentAttemptView } from "../ipc/generated/CurrentAttemptView";
import type { DeviceInstructions } from "../ipc/generated/DeviceInstructions";
import type { IpcError } from "../ipc/generated/IpcError";
import page from "./Page.module.css";
import styles from "./Settings.module.css";

const DECORATIVE_ALT = "";

const CANCELLABLE: readonly AttemptPhase[] = ["browser_pending", "fallback_available", "device_pending", "verifying"];

function Avatar({ account, revision }: { account: AccountSummary; revision: number }) {
  const [image, setImage] = useState<{ revision: number; src: string } | null>(null);
  const { uuid, username } = account;
  useEffect(() => {
    let current = true;
    void accountsAvatar(uuid).then((bytes) => {
      if (!current) return;
      const png = new Uint8Array(bytes);
      const encoded = Array.from(png, (byte) => String.fromCharCode(byte)).join("");
      setImage(png.length === 0 ? null : { revision, src: `data:image/png;base64,${btoa(encoded)}` });
    }).catch(() => {
      if (current) setImage(null);
    });
    return () => { current = false; };
  }, [uuid, revision]);
  return image?.revision === revision
    ? <img src={image.src} alt={DECORATIVE_ALT} width={32} height={32} />
    : <span aria-hidden>{username.slice(0, 1).toUpperCase()}</span>;
}

function DeviceCode({ device }: { device: DeviceInstructions }) {
  const { t } = useTranslation();
  const [visible, setVisible] = useState(() => Date.now() < device.expiresAt);
  const [clipboard, setClipboard] = useState<"copied" | "copyFailed" | null>(null);
  useEffect(() => {
    const check = () => {
      const delay = device.expiresAt - Date.now();
      if (delay <= 0) setVisible(false);
      return delay;
    };
    const timer = window.setTimeout(check, Math.max(0, Math.min(check(), 2147483647)));
    window.addEventListener("focus", check);
    return () => {
      window.clearTimeout(timer);
      window.removeEventListener("focus", check);
    };
  }, [device.expiresAt]);
  const copy = async (value: string) => {
    if (Date.now() >= device.expiresAt) {
      setVisible(false);
      return;
    }
    try {
      await navigator.clipboard.writeText(value);
      setClipboard("copied");
    } catch {
      setClipboard("copyFailed");
    }
  };
  if (!visible) return null;
  return (
    <>
      <p>{t("accounts.deviceInstructions")}</p>
      <p className={styles.path}>{device.verificationUri}</p>
      <p><strong>{device.userCode}</strong></p>
      <div className={styles.actions}>
        <button className={styles.button} type="button" onClick={() => void copy(device.verificationUri)}>
          {t("accounts.copyAddress")}
        </button>
        <button className={styles.button} type="button" onClick={() => void copy(device.userCode)}>
          {t("accounts.copyDeviceCode")}
        </button>
      </div>
      {clipboard === null ? null : <p role="status">{t(`accounts.${clipboard}`)}</p>}
    </>
  );
}

export function Accounts() {
  const { t } = useTranslation();
  const [list, setList] = useState<AccountsView | null>(null);
  const [view, setView] = useState<CurrentAttemptView | null>(null);
  const [error, setError] = useState<IpcError | null>(null);
  const [progress, setProgress] = useState<AccountProgress | null>(null);
  const [working, setWorking] = useState(false);

  const mergeList = useCallback((snapshot: AccountsView) => {
    setList((previous) => previous && previous.revision > snapshot.revision ? previous : snapshot);
  }, []);
  const mergeAttempt = useCallback((snapshot: CurrentAttemptView) => {
    setView((previous) => previous && previous.revision > snapshot.revision ? previous : snapshot);
  }, []);

  useEffect(() => {
    let current = true;
    const unlisten: (() => void)[] = [];
    const remember = (stop: () => void) => {
      if (current) unlisten.push(stop);
      else stop();
    };
    const report = (raw: unknown) => {
      if (current) setError(toLauncherError(raw).ipc);
    };
    const readList = () => {
      void accountsList().then((next) => { if (current) mergeList(next); }).catch(report);
    };
    const readAttempt = () => {
      void accountsAttempt().then((next) => { if (current) mergeAttempt(next); }).catch(report);
    };
    void Promise.all([
      onAccountsChanged(readList).then(remember),
      onAccountOperationProgress((next) => {
        if (!current) return;
        setProgress((previous) => previous && previous.revision >= next.revision ? previous : next);
      }).then(remember),
      onAccountAttemptChanged(({ revision, attempt }) => {
        if (!current) return;
        setView((previous) => {
          if (previous && previous.revision >= revision) return previous;
          return { revision, attempt: attempt === null ? null : { ...attempt, error: null, device: null } };
        });
        readAttempt();
      }).then(remember),
    ]).then(() => {
      if (current) {
        readList();
        readAttempt();
      }
    }).catch(report);
    return () => {
      current = false;
      unlisten.forEach((stop) => stop());
    };
  }, [mergeAttempt, mergeList]);

  const runAttempt = async (operation: () => Promise<CurrentAttemptView>) => {
    setWorking(true);
    setError(null);
    try { mergeAttempt(await operation()); }
    catch (raw) { setError(toLauncherError(raw).ipc); }
    finally { setWorking(false); }
  };
  const runAccount = async (operation: () => Promise<AccountsView>) => {
    setWorking(true);
    setError(null);
    try { mergeList(await operation()); }
    catch (raw) { setError(toLauncherError(raw).ipc); }
    finally { setWorking(false); }
  };
  const attempt = view?.attempt;
  const phase = attempt?.phase;
  const busy = phase !== undefined && (CANCELLABLE.includes(phase) || phase === "committing" || phase === "registration_pending");

  return (
    <section className={page.page}>
      <h1 className={page.title}>{t("nav.accounts")}</h1>
      <button className={styles.button} type="button" disabled={working || busy} onClick={() => void runAttempt(() => accountsAdd())}>
        {t("accounts.add")}
      </button>
      {error === null ? null : <ErrorNotice error={error} />}
      {attempt ? (
        <section className={styles.group}>
          <p role="status">{t(`accounts.attempt.${attempt.phase}`)}</p>
          {attempt.error === null ? null : <ErrorNotice error={{ code: attempt.error, params: {} }} />}
          {attempt.phase === "device_pending" && attempt.device !== null ? (
            <DeviceCode key={attempt.id} device={attempt.device} />
          ) : null}
          <div className={styles.actions}>
            {attempt.phase === "fallback_available" ? (
              <button className={styles.button} type="button" disabled={working} onClick={() => void runAttempt(() => accountsUseDeviceCode(attempt.id))}>
                {t("accounts.fallback")}
              </button>
            ) : null}
            {CANCELLABLE.includes(attempt.phase) ? (
              <button className={styles.button} type="button" disabled={working} onClick={() => void runAttempt(() => accountsCancel(attempt.id))}>
                {t("accounts.cancel")}
              </button>
            ) : null}
          </div>
        </section>
      ) : null}
      {progress !== null
        ? <p role="status">{t(`accounts.progress.${progress.step}`)}</p> : null}
      {list?.accounts.length === 0 ? <p>{t("accounts.empty")}</p> : null}
      {list?.accounts.map((account) => (
        <article className={styles.group} key={account.uuid}>
          <div className={styles.path}>
            <Avatar account={account} revision={list.revision} />
            <strong>{account.username}</strong>
            {list.activeUuid === account.uuid ? <span className={styles.badge}>{t("accounts.active")}</span> : null}
          </div>
          <p className={styles.help}>{t(`accounts.session.${account.state}`)}</p>
          <div className={styles.actions}>
            {account.state === "removal_pending" ? (
              <button className={styles.button} type="button" disabled={working} onClick={() => void runAccount(() => accountsRetry(account.uuid))}>
                {t("accounts.retryRemove")}
              </button>
            ) : (
              <>
                <button className={styles.button} type="button" disabled={working || list.activeUuid === account.uuid} onClick={() => void runAccount(() => accountsSelect(account.uuid))}>
                  {t("accounts.select")}
                </button>
                {account.state === "reauthentication_required" ? (
                  <button className={styles.button} type="button" disabled={working || busy} onClick={() => void runAttempt(() => accountsAdd(account.uuid))}>
                    {t("accounts.reauthenticate")}
                  </button>
                ) : null}
                {account.state === "offline" || account.state === "unavailable" ? (
                  <button className={styles.button} type="button" disabled={working} onClick={() => void runAccount(() => accountsRetry(account.uuid))}>
                    {t("accounts.retry")}
                  </button>
                ) : null}
                <button className={styles.button} type="button" disabled={working} onClick={() => void runAccount(() => accountsRemove(account.uuid))}>
                  {t("accounts.remove")}
                </button>
              </>
            )}
          </div>
        </article>
      ))}
    </section>
  );
}
