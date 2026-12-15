import { useCallback, useEffect, useState } from 'react'
import { AuroraButton, StageBackdropFx, StageCrest, TopBar } from '@desktoolkit/ui'
import type { State } from './types'
import * as api from './api'
import ScenePanel from './components/ScenePanel'
import Icon from './components/Icon'
import StorageModal from './components/StorageModal'
import ProxyModal from './components/ProxyModal'
import Toasts, { type Toast } from './components/Toasts'
import ApiPanel from './components/ApiPanel'
import VaultPanel from './components/VaultPanel'
import { StartupLockModal, StartupLockScreen } from './components/StartupLock'
import {
  isStartupSessionUnlocked,
  lockStartupSession,
  readStartupLockConfig,
  touchStartupActivity,
  type StartupLockConfig,
} from './startupLock'

let toastSeq = 0
const pages = [
  { id: 'codex', title: 'Codex', mark: 'C' },
  { id: 'claude', title: 'Claude', mark: '✳' },
  { id: 'api', title: 'API Probe', mark: 'A' },
  { id: 'vault', title: '密钥备忘', mark: '✦' },
] as const

export default function App() {
  const [lockConfig, setLockConfig] = useState<StartupLockConfig>(() =>
    readStartupLockConfig(),
  )
  const [unlocked, setUnlocked] = useState<boolean>(() =>
    isStartupSessionUnlocked(readStartupLockConfig()),
  )
  const [lockModalOpen, setLockModalOpen] = useState(false)

  const [state, setState] = useState<State | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [toasts, setToasts] = useState<Toast[]>([])
  const [activePage, setActivePage] = useState<'codex' | 'claude' | 'api' | 'vault'>('codex')
  const [storageOpen, setStorageOpen] = useState(false)
  const [proxyOpen, setProxyOpen] = useState(false)
  const [proxyBusy, setProxyBusy] = useState(false)
  const [storageRevision, setStorageRevision] = useState(0)

  const isLocked = lockConfig.enabled && !unlocked

  const pushToast = useCallback((kind: Toast['kind'], text: string) => {
    const id = ++toastSeq
    setToasts((ts) => [...ts, { id, kind, text }])
    window.setTimeout(() => setToasts((ts) => ts.filter((t) => t.id !== id)), 4200)
  }, [])

  const lockNow = useCallback(() => {
    lockStartupSession()
    setUnlocked(false)
    setLockConfig(readStartupLockConfig())
  }, [])

  useEffect(() => {
    const checkIdle = () => {
      const fresh = readStartupLockConfig()
      setLockConfig(fresh)
      if (fresh.enabled && !isStartupSessionUnlocked(fresh)) {
        setUnlocked(false)
      }
    }
    const onActivity = () => {
      if (!isLocked && lockConfig.enabled) {
        touchStartupActivity()
      }
    }
    window.addEventListener('focus', checkIdle)
    document.addEventListener('visibilitychange', checkIdle)
    window.addEventListener('pointerdown', onActivity)
    window.addEventListener('keydown', onActivity)
    return () => {
      window.removeEventListener('focus', checkIdle)
      document.removeEventListener('visibilitychange', checkIdle)
      window.removeEventListener('pointerdown', onActivity)
      window.removeEventListener('keydown', onActivity)
    }
  }, [isLocked, lockConfig.enabled])

  const refresh = useCallback(async () => {
    try {
      setState(await api.getState())
      setLoadError(null)
    } catch (e) {
      setLoadError(String(e))
    }
  }, [])

  useEffect(() => {
    if (!isLocked) {
      void refresh()
    }
  }, [refresh, isLocked])

  const toggleProxy = async () => {
    if (!state || proxyBusy) return
    setProxyBusy(true)
    try {
      const enabled = !state.proxy.enabled
      setState(await api.saveProxySettings({ ...state.proxy, enabled }))
      pushToast('success', enabled ? '地区代理已开启' : '地区代理已关闭')
    } catch (e) {
      pushToast('error', String(e))
    } finally {
      setProxyBusy(false)
    }
  }

  const storageModal = storageOpen && (
    <StorageModal
      current={state?.data_dir}
      onClose={() => setStorageOpen(false)}
      onChange={(next) => {
        setState(next)
        setLoadError(null)
        setStorageRevision((v) => v + 1)
        pushToast('success', '已切换数据目录')
      }}
    />
  )

  const brandIcon = (
    <span className="deskapi-brand-mark">
      <Icon name="layers" size={14} />
    </span>
  )

  if (isLocked) {
    return (
      <div className="deskapi-stage luminous-stage lm-stage-enter">
        <StageBackdropFx />
        <TopBar title="DeskAPI" subtitle="你的 API，井然有序。" icon={brandIcon} />
        <StageCrest />
        <StartupLockScreen
          config={lockConfig}
          onConfigChange={setLockConfig}
          onUnlocked={(next) => {
            setLockConfig(next)
            setUnlocked(true)
          }}
        />
        <Toasts toasts={toasts} />
      </div>
    )
  }

  if (loadError) {
    return (
      <div className="deskapi-stage luminous-stage">
        <StageBackdropFx />
        <TopBar title="DeskAPI" subtitle="你的 API，井然有序。" icon={brandIcon} />
        <StageCrest />
        <div className="app app-center">
          <div className="fatal glass-elev luminous-float-box">
            <h2>加载失败</h2>
            <p>{loadError}</p>
            <div className="fatal-actions">
              <AuroraButton className="btn btn-primary" onClick={refresh}>
                重试
              </AuroraButton>
              <button className="btn btn-ghost" onClick={() => setStorageOpen(true)}>
                选择数据目录
              </button>
            </div>
          </div>
          {storageModal}
        </div>
      </div>
    )
  }

  if (!state) {
    return (
      <div className="deskapi-stage luminous-stage">
        <StageBackdropFx />
        <TopBar title="DeskAPI" subtitle="你的 API，井然有序。" icon={brandIcon} />
        <StageCrest active />
        <div className="app app-center">
          <div className="loading">正在准备配置…</div>
        </div>
      </div>
    )
  }

  return (
    <div className="deskapi-stage luminous-stage lm-stage-enter">
      <StageBackdropFx />
      <TopBar
        title="DeskAPI"
        subtitle="你的 API，井然有序。"
        icon={brandIcon}
        center={
          <nav className="page-tabs" aria-label="配置场景" role="tablist">
            {pages.map((page, index) => (
              <button
                key={page.id}
                id={`tab-${page.id}`}
                role="tab"
                aria-selected={activePage === page.id}
                aria-controls={`panel-${page.id}`}
                tabIndex={activePage === page.id ? 0 : -1}
                className={`page-tab${activePage === page.id ? ' active aurora-sheath-calm' : ''}`}
                onClick={() => setActivePage(page.id)}
                onKeyDown={(e) => {
                  if (!['ArrowLeft', 'ArrowRight', 'Home', 'End'].includes(e.key)) return
                  e.preventDefault()
                  const next =
                    e.key === 'Home'
                      ? pages[0]
                      : e.key === 'End'
                        ? pages[pages.length - 1]
                        : pages[
                            (index + (e.key === 'ArrowRight' ? 1 : pages.length - 1)) % pages.length
                          ]
                  setActivePage(next.id)
                  document.getElementById(`tab-${next.id}`)?.focus()
                }}
              >
                <span className={`tab-mark ${page.id}`} aria-hidden="true">
                  {page.mark}
                </span>
                {page.title}
              </button>
            ))}
          </nav>
        }
        actions={
          <>
            <div className="proxy-control">
              <button
                className={`proxy-toggle${state.proxy.enabled ? ' active' : ''}`}
                role="switch"
                aria-checked={state.proxy.enabled}
                disabled={proxyBusy}
                onClick={() => void toggleProxy()}
              >
                <span className="proxy-dot" />
                地区代理 {state.proxy.enabled ? '已开启' : '已关闭'}
              </button>
              <button
                className="icon-btn proxy-settings"
                aria-label="地区代理设置"
                title="地区代理设置"
                onClick={() => setProxyOpen(true)}
              >
                <Icon name="more" size={15} />
              </button>
            </div>

            {lockConfig.enabled && (
              <button
                className="icon-btn"
                aria-label="立即锁定"
                title="立即锁定 DeskAPI"
                onClick={lockNow}
              >
                <Icon name="lock" size={14.5} />
              </button>
            )}
            <button
              className={`data-button icon-btn${lockConfig.enabled ? ' lock-active' : ''}`}
              aria-label="启动锁"
              title="启动密码保护设置"
              onClick={() => setLockModalOpen(true)}
            >
              <Icon name={lockConfig.enabled ? 'lock' : 'unlock'} size={14.5} />
              <span>启动锁</span>
            </button>

            <button
              className="data-button icon-btn"
              aria-label="数据目录设置"
              title={state.data_dir}
              onClick={() => setStorageOpen(true)}
            >
              <Icon name="folder" size={15} />
              <span>数据目录</span>
            </button>
          </>
        }
      />
      <StageCrest active={proxyBusy} />

      <div className="app">
        <main className="page-content" key={storageRevision}>
          {(['codex', 'claude'] as const).map((scene) => (
            <div
              key={scene}
              className="scene-page"
              id={`panel-${scene}`}
              role="tabpanel"
              aria-labelledby={`tab-${scene}`}
              hidden={activePage !== scene}
            >
              <ScenePanel
                scene={scene}
                state={state}
                onState={(next) => setState((old) => (old?.data_dir === next.data_dir ? next : old))}
                pushToast={pushToast}
              />
            </div>
          ))}
          <div
            id="panel-api"
            role="tabpanel"
            className="scene-page api-page"
            aria-labelledby="tab-api"
            hidden={activePage !== 'api'}
          >
            <ApiPanel visible={activePage === 'api'} pushToast={pushToast} />
          </div>
          <div
            id="panel-vault"
            role="tabpanel"
            className="scene-page api-page"
            aria-labelledby="tab-vault"
            hidden={activePage !== 'vault'}
          >
            <VaultPanel visible={activePage === 'vault'} pushToast={pushToast} />
          </div>
        </main>
      </div>

      <Toasts toasts={toasts} />
      {storageModal}
      {lockModalOpen && (
        <StartupLockModal
          config={lockConfig}
          onClose={() => setLockModalOpen(false)}
          onSaved={setLockConfig}
          onLockNow={lockNow}
          onNotify={pushToast}
        />
      )}
      {proxyOpen && (
        <ProxyModal
          current={state.proxy}
          onClose={() => setProxyOpen(false)}
          onChange={(next) => {
            setState(next)
            pushToast('success', '地区代理设置已保存')
            setProxyOpen(false)
          }}
        />
      )}
    </div>
  )
}
