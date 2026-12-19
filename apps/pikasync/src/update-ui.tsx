import type { ComponentChildren } from 'preact';
import { useCallback, useEffect, useRef, useState } from 'preact/hooks';
import { getVersion } from '@tauri-apps/api/app';
import type { Update } from '@tauri-apps/plugin-updater';
import { api } from './api';
import {
  CHANGELOG,
  resolveUpdateChangelogText,
  shouldShowWhatsNew,
  type ChangelogEntry,
} from './changelog';
import { Icon } from './icons';
import {
  checkForUpdate,
  downloadAndInstall,
  downloadUpdate,
  formatUpdateError,
  installAndRelaunch,
  readLastVersion,
  readUpdatePrefs,
  writeLastVersion,
  writeUpdatePrefs,
  type UpdatePrefs,
} from './updater';

type Stage = 'idle' | 'checking' | 'latest' | 'available' | 'downloading' | 'ready' | 'error';

export interface UpdaterController {
  version: string;
  signingConfigured: boolean;
  prefs: UpdatePrefs;
  stage: Stage;
  availableVersion: string;
  notes: string;
  progress: number;
  message: string;
  downloaded: boolean;
  updateOpen: boolean;
  changelogOpen: boolean;
  highlightVersion: string | null;
  openUpdate: () => void;
  closeUpdate: () => void;
  openChangelog: (highlight?: string | null) => void;
  closeChangelog: () => void;
  check: () => Promise<void>;
  install: () => Promise<void>;
  setPrefs: (patch: Partial<UpdatePrefs>) => void;
}

const AUTO_CHECK_DELAY_MS = 3000;
const AUTO_CHECK_INTERVAL_MS = 4 * 60 * 60 * 1000;

export function useUpdater(): UpdaterController {
  const [version, setVersion] = useState('');
  const [signingConfigured, setSigningConfigured] = useState(false);
  const [prefs, setPrefsState] = useState<UpdatePrefs>(() => readUpdatePrefs());
  const [stage, setStage] = useState<Stage>('idle');
  const [availableVersion, setAvailableVersion] = useState('');
  const [notes, setNotes] = useState('');
  const [progress, setProgress] = useState(0);
  const [message, setMessage] = useState('');
  const [downloaded, setDownloaded] = useState(false);
  const [updateOpen, setUpdateOpen] = useState(false);
  const [changelogOpen, setChangelogOpen] = useState(false);
  const [highlightVersion, setHighlightVersion] = useState<string | null>(null);

  const pendingRef = useRef<Update | null>(null);
  const availableVersionRef = useRef('');
  const downloadedRef = useRef(false);
  const prefsRef = useRef(prefs);
  const signingRef = useRef(false);
  const checkingRef = useRef(false);

  prefsRef.current = prefs;
  signingRef.current = signingConfigured;
  availableVersionRef.current = availableVersion;
  downloadedRef.current = downloaded;

  const setPrefs = useCallback((patch: Partial<UpdatePrefs>) => {
    setPrefsState((prev) => {
      const next = { ...prev, ...patch };
      writeUpdatePrefs(next);
      return next;
    });
  }, []);

  const openChangelog = useCallback((highlight?: string | null) => {
    setHighlightVersion(highlight ?? null);
    setChangelogOpen(true);
  }, []);

  const closeChangelog = useCallback(() => {
    setChangelogOpen(false);
    setHighlightVersion(null);
  }, []);

  // 同步读取上次启动版本，避免开发模式双挂载并发覆盖导致升级日志不弹出
  useEffect(() => {
    let active = true;
    const stored = readLastVersion();
    void (async () => {
      try {
        const [current, configured] = await Promise.all([
          getVersion(),
          api.updaterConfigured().catch(() => false),
        ]);
        if (!active) return;
        setVersion(current);
        setSigningConfigured(configured);
        signingRef.current = configured;
        if (shouldShowWhatsNew(current, stored)) {
          setHighlightVersion(current);
          setChangelogOpen(true);
        }
        writeLastVersion(current);
      } catch {
        // 非 Tauri 环境跳过
      }
    })();
    return () => {
      active = false;
    };
  }, []);

  const runCheck = useCallback(async (silent: boolean) => {
    if (checkingRef.current) return;
    checkingRef.current = true;
    if (!silent) {
      setStage('checking');
      setMessage('');
    }
    try {
      const result = await checkForUpdate();
      if (!result.available || !result.update || !result.version) {
        pendingRef.current = null;
        setAvailableVersion('');
        setNotes('');
        setDownloaded(false);
        if (!silent) {
          setStage('latest');
          setMessage('');
        } else {
          setStage((prev) => (prev === 'available' || prev === 'ready' ? 'idle' : prev));
        }
        return;
      }

      const sameVersion = availableVersionRef.current === result.version;
      pendingRef.current = result.update;
      setAvailableVersion(result.version);
      setNotes(resolveUpdateChangelogText(result.version, result.notes ?? result.update.body));
      setMessage('');

      if (sameVersion && downloadedRef.current) {
        setStage('ready');
        return;
      }
      setDownloaded(false);
      setStage('available');

      if (silent && prefsRef.current.autoDownload && signingRef.current) {
        setStage('downloading');
        setProgress(0);
        try {
          await downloadUpdate(result.update, (done, total) => {
            setProgress(total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0);
          });
          setDownloaded(true);
          setProgress(100);
          setStage('ready');
          setUpdateOpen(true);
        } catch (err) {
          setStage('available');
          setMessage(formatUpdateError(err));
        }
      }
    } catch (err) {
      if (!silent) {
        setStage('error');
        setMessage(formatUpdateError(err));
      }
    } finally {
      checkingRef.current = false;
    }
  }, []);

  // 启动静默检查与定时检查（遵循 autoCheck 开关；未配置更新源或断网时不打扰）
  useEffect(() => {
    const timer = window.setTimeout(() => {
      if (prefsRef.current.autoCheck) void runCheck(true);
    }, AUTO_CHECK_DELAY_MS);
    const interval = window.setInterval(() => {
      if (prefsRef.current.autoCheck) void runCheck(true);
    }, AUTO_CHECK_INTERVAL_MS);
    return () => {
      window.clearTimeout(timer);
      window.clearInterval(interval);
    };
  }, [runCheck]);

  const install = useCallback(async () => {
    const update = pendingRef.current;
    if (!update || !signingRef.current) return;
    setMessage('');
    if (downloadedRef.current) {
      try {
        await installAndRelaunch(update);
      } catch (err) {
        setStage('ready');
        setMessage(formatUpdateError(err));
      }
      return;
    }
    setStage('downloading');
    setProgress(0);
    try {
      await downloadAndInstall(update, (done, total) => {
        setProgress(total > 0 ? Math.min(100, Math.round((done / total) * 100)) : 0);
      });
      setDownloaded(true);
      setStage('ready');
    } catch (err) {
      setStage('available');
      setMessage(formatUpdateError(err));
    }
  }, []);

  return {
    version,
    signingConfigured,
    prefs,
    stage,
    availableVersion,
    notes,
    progress,
    message,
    downloaded,
    updateOpen,
    changelogOpen,
    highlightVersion,
    openUpdate: useCallback(() => setUpdateOpen(true), []),
    closeUpdate: useCallback(() => setUpdateOpen(false), []),
    openChangelog,
    closeChangelog,
    check: useCallback(() => runCheck(false), [runCheck]),
    install,
    setPrefs,
  };
}

function Modal({
  title,
  onClose,
  children,
}: {
  title: string;
  onClose: () => void;
  children: ComponentChildren;
}) {
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (event.key === 'Escape') onClose();
    };
    window.addEventListener('keydown', onKey);
    return () => window.removeEventListener('keydown', onKey);
  }, [onClose]);

  return (
    <div
      class="modal-backdrop"
      role="presentation"
      onClick={(event) => {
        if (event.target === event.currentTarget) onClose();
      }}
    >
      <div class="modal card" role="dialog" aria-modal="true" aria-label={title}>
        <div class="modal-head">
          <h2>{title}</h2>
          <button class="plain compact" aria-label="关闭" onClick={onClose}>
            <Icon name="close" />
          </button>
        </div>
        <div class="modal-body">{children}</div>
      </div>
    </div>
  );
}

function EntryView({ entry, highlight }: { entry: ChangelogEntry; highlight: boolean }) {
  return (
    <article class={'changelog-entry' + (highlight ? ' current' : '')}>
      <div class="changelog-entry-head">
        <strong>v{entry.version}</strong>
        {highlight && <span class="badge">当前版本</span>}
        <small>{entry.date}</small>
      </div>
      {entry.added.length > 0 && (
        <div class="changelog-section">
          <div class="changelog-section-title">新增功能</div>
          <ul>
            {entry.added.map((line, i) => (
              <li key={i}>{line}</li>
            ))}
          </ul>
        </div>
      )}
      {entry.fixed.length > 0 && (
        <div class="changelog-section">
          <div class="changelog-section-title">修复与优化</div>
          <ul>
            {entry.fixed.map((line, i) => (
              <li key={i}>{line}</li>
            ))}
          </ul>
        </div>
      )}
    </article>
  );
}

export function VersionButton({ updater }: { updater: UpdaterController }) {
  const hasUpdate = !!updater.availableVersion;
  const label = updater.downloaded
    ? `待重启 v${updater.availableVersion}`
    : hasUpdate
      ? `新版本 v${updater.availableVersion}`
      : updater.version
        ? `v${updater.version}`
        : '版本';
  return (
    <button
      type="button"
      class={'version-pill' + (hasUpdate ? ' has-update' : '')}
      title={hasUpdate ? `发现新版本 v${updater.availableVersion}，点击查看` : '查看版本与更新'}
      onClick={updater.openUpdate}
    >
      {hasUpdate && <Icon name="download" size={13} />}
      <span>{label}</span>
    </button>
  );
}

export function UpdateModals({ updater }: { updater: UpdaterController }) {
  const busy = updater.stage === 'checking' || updater.stage === 'downloading';
  return (
    <>
      {updater.updateOpen && (
        <Modal title="版本与更新" onClose={updater.closeUpdate}>
          <div class="update-summary">
            <div>
              <strong>PikaSync</strong>
              <small>
                {updater.version ? `当前版本 v${updater.version}` : '正在读取版本号…'}
              </small>
            </div>
            <div class="update-actions">
              <button
                type="button"
                onClick={() => updater.openChangelog(updater.version || null)}
              >
                <Icon name="info" size={14} />更新日志
              </button>
              <button
                type="button"
                disabled={busy}
                onClick={() => void updater.check()}
              >
                <Icon name="refresh" size={14} />
                {updater.stage === 'checking' ? '检查中…' : '检查更新'}
              </button>
            </div>
          </div>

          {!updater.signingConfigured && (
            <p class="notice">
              当前构建尚未配置更新签名公钥，仅支持检查清单与查看日志。配置签名密钥后即可启用下载与自动安装。
            </p>
          )}

          {updater.stage !== 'idle' && (
            <div class={'update-status ' + updater.stage} role="status">
              {updater.stage === 'checking' && <span>正在检查更新…</span>}
              {updater.stage === 'latest' && (
                <>
                  <Icon name="check" size={15} />
                  <span>当前已是最新版本</span>
                </>
              )}
              {updater.stage === 'available' && (
                <>
                  <span class="update-msg">
                    <Icon name="download" size={15} />
                    发现新版本 v{updater.availableVersion}
                  </span>
                  <button
                    type="button"
                    class="primary"
                    disabled={!updater.signingConfigured}
                    title={updater.signingConfigured ? undefined : '需先配置更新签名公钥'}
                    onClick={() => void updater.install()}
                  >
                    下载并安装
                  </button>
                </>
              )}
              {updater.stage === 'downloading' && (
                <div class="update-downloading">
                  <span>正在下载更新… {updater.progress}%</span>
                  <progress value={updater.progress} max="100" aria-label="更新下载进度" />
                </div>
              )}
              {updater.stage === 'ready' && (
                <>
                  <span class="update-msg">
                    <Icon name="check" size={15} />
                    新版本 v{updater.availableVersion} 已下载就绪
                  </span>
                  <button
                    type="button"
                    class="primary"
                    disabled={!updater.signingConfigured}
                    onClick={() => void updater.install()}
                  >
                    立即重启更新
                  </button>
                </>
              )}
              {updater.stage === 'error' && (
                <span class="update-err">{updater.message || '检查更新失败，请稍后重试。'}</span>
              )}
            </div>
          )}

          {updater.message && updater.stage !== 'error' && (
            <p class="error" role="alert">{updater.message}</p>
          )}

          {(updater.stage === 'available' || updater.stage === 'ready') && updater.notes && (
            <div class="update-notes">{updater.notes}</div>
          )}

          <div class="update-prefs">
            <label>
              <span>启动时自动检查更新</span>
              <input
                type="checkbox"
                checked={updater.prefs.autoCheck}
                onChange={(event) => updater.setPrefs({ autoCheck: event.currentTarget.checked })}
              />
            </label>
            <label>
              <span>发现新版本时自动下载</span>
              <input
                type="checkbox"
                checked={updater.prefs.autoDownload}
                disabled={!updater.signingConfigured}
                onChange={(event) => updater.setPrefs({ autoDownload: event.currentTarget.checked })}
              />
            </label>
          </div>
        </Modal>
      )}

      {updater.changelogOpen && (
        <Modal title="更新日志" onClose={updater.closeChangelog}>
          <div class="changelog-list">
            {CHANGELOG.map((entry) => (
              <EntryView
                key={entry.version}
                entry={entry}
                highlight={updater.highlightVersion === entry.version}
              />
            ))}
          </div>
        </Modal>
      )}
    </>
  );
}
