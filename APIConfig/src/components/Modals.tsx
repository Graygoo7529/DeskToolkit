import { useEffect, useId, useRef, useState } from 'react'
import { AuroraButton, Segmented } from '@desktoolkit/ui'
import Icon from './Icon'
import { open } from '@tauri-apps/plugin-dialog'
import type { Home, Provider, ProxyMode } from '../types'

function useEscape(onClose: () => void) {
  useEffect(() => {
    const handler = (e: KeyboardEvent) => e.key === 'Escape' && onClose()
    window.addEventListener('keydown', handler)
    return () => window.removeEventListener('keydown', handler)
  }, [onClose])
}

export function ModalShell({
  title,
  children,
  onClose,
  drawer = false,
}: {
  title: string
  children: React.ReactNode
  onClose: () => void
  drawer?: boolean
}) {
  useEscape(onClose)
  const id = useId()
  const ref = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const previous = document.activeElement as HTMLElement | null
    const focusable = ref.current?.querySelector<HTMLElement>('input, select, button, [tabindex="0"]')
    focusable?.focus()
    return () => {
      if (previous?.isConnected) previous.focus()
    }
  }, [])
  return (
    <div
      className={`overlay${drawer ? ' drawer-overlay' : ''}`}
      onMouseDown={(e) => e.target === e.currentTarget && onClose()}
    >
      <div
        className={`modal glass-elev luminous-float-box${drawer ? ' drawer' : ''}`}
        role="dialog"
        aria-modal="true"
        aria-labelledby={id}
        ref={ref}
        onKeyDown={(e) => {
          if (e.key !== 'Tab') return
          const nodes = Array.from(
            ref.current?.querySelectorAll<HTMLElement>(
              'button:not(:disabled), input:not(:disabled), select:not(:disabled), summary, [tabindex="0"]',
            ) ?? [],
          ).filter((el) => el.getClientRects().length)
          const first = nodes[0]
          const last = nodes[nodes.length - 1]
          if (e.shiftKey && document.activeElement === first) {
            e.preventDefault()
            last?.focus()
          } else if (!e.shiftKey && document.activeElement === last) {
            e.preventDefault()
            first?.focus()
          }
        }}
      >
        <div className="dialog-head">
          <h3 className="modal-title" id={id}>
            {title}
          </h3>
          <button className="icon-btn" aria-label="关闭" onClick={onClose}>
            <Icon name="close" />
          </button>
        </div>
        {children}
      </div>
    </div>
  )
}

export function HomeModal({
  original,
  onClose,
  onSave,
}: {
  original: Home | null
  onClose: () => void
  onSave: (originalName: string | null, name: string, location: string) => void
}) {
  const [name, setName] = useState(original?.name ?? '')
  const [location, setLocation] = useState(original?.location ?? '')

  const pickDir = async () => {
    try {
      const dir = await open({ directory: true, title: '选择 .codex 目录' })
      if (typeof dir === 'string') setLocation(dir)
    } catch {
      /* 用户取消 */
    }
  }

  return (
    <ModalShell title={original ? '编辑 Home' : '添加 Home'} onClose={onClose}>
      <label className="field">
        <span>名称</span>
        <input
          autoFocus
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="例如 stable"
        />
      </label>
      <label className="field">
        <span>.codex 目录位置</span>
        <div className="input-with-btn">
          <input
            value={location}
            onChange={(e) => setLocation(e.target.value)}
            placeholder="例如 C:\Users\you\.codex"
          />
          <button className="btn btn-ghost" onClick={pickDir}>
            浏览…
          </button>
        </div>
      </label>
      <div className="modal-actions">
        <button className="btn btn-ghost" onClick={onClose}>
          取消
        </button>
        <AuroraButton
          className="btn btn-primary"
          disabled={!name.trim() || !location.trim()}
          onClick={() => onSave(original?.name ?? null, name, location)}
        >
          保存
        </AuroraButton>
      </div>
    </ModalShell>
  )
}

export function ProviderModal({
  original,
  onClose,
  onSave,
  onLoadKey,
}: {
  original: Provider | null
  onClose: () => void
  onSave: (
    originalName: string | null,
    name: string,
    url: string,
    key: string,
    proxyMode: ProxyMode,
  ) => void
  onLoadKey?: (name: string) => Promise<string>
}) {
  const [name, setName] = useState(original?.name ?? '')
  const [url, setUrl] = useState(original?.url ?? '')
  const [key, setKey] = useState('')
  const [showKey, setShowKey] = useState(false)
  const [keyLoading, setKeyLoading] = useState(false)
  const [copiedKey, setCopiedKey] = useState(false)
  const [proxyMode, setProxyMode] = useState<ProxyMode>(original?.proxy_mode ?? 'global')
  const dirtyKeyRef = useRef(false)

  useEffect(() => {
    if (!original || !onLoadKey) return
    let active = true
    setKeyLoading(true)
    void onLoadKey(original.name)
      .then((loaded) => {
        if (active && typeof loaded === 'string' && !dirtyKeyRef.current) {
          setKey(loaded)
        }
      })
      .catch(() => undefined)
      .finally(() => {
        if (active) setKeyLoading(false)
      })
    return () => {
      active = false
    }
  }, [original, onLoadKey])

  const copyKey = async () => {
    if (!key) return
    try {
      await navigator.clipboard.writeText(key)
      setCopiedKey(true)
      window.setTimeout(() => setCopiedKey(false), 1500)
    } catch {
      /* noop */
    }
  }

  return (
    <ModalShell title={original ? '编辑 Provider' : '添加 Provider'} onClose={onClose}>
      <label className="field">
        <span>名称</span>
        <input
          autoFocus
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="例如 Example Provider"
        />
      </label>
      <label className="field">
        <span>Base URL</span>
        <input
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder="https://api.example.com"
        />
      </label>
      <label className="field">
        <span>API Key</span>
        <div className="input-with-btn">
          <input
            aria-label="API Key"
            type={showKey ? 'text' : 'password'}
            autoComplete="off"
            value={key}
            onChange={(e) => {
              dirtyKeyRef.current = true
              setKey(e.target.value)
            }}
            placeholder={
              keyLoading
                ? '正在读取已配置 Key…'
                : original
                  ? '留空则保留当前 Key'
                  : '输入 API Key'
            }
          />
          {key && (
            <button
              type="button"
              className="btn btn-ghost"
              aria-label="复制 API Key"
              title="复制 API Key"
              onClick={() => void copyKey()}
            >
              <Icon name={copiedKey ? 'check' : 'copy'} size={14} />
            </button>
          )}
          <button
            type="button"
            className="btn btn-ghost"
            onClick={() => setShowKey((s) => !s)}
          >
            {showKey ? '隐藏' : '显示'}
          </button>
        </div>
      </label>

      <div className="field">
        <span>查询探测地区代理</span>
        <Segmented
          ariaLabel="Provider 地区代理策略"
          value={proxyMode}
          onChange={setProxyMode}
          options={[
            { value: 'global', label: '跟随全局' },
            { value: 'on', label: '启用代理' },
            { value: 'off', label: '强制直连' },
          ]}
        />
        <small className="field-hint">
          控制连接测试、模型发现与额度查询是否走地区代理；不影响写入目标 Home 的配置文件。
        </small>
      </div>

      <div className="modal-actions">
        <button className="btn btn-ghost" onClick={onClose}>
          取消
        </button>
        <AuroraButton
          className="btn btn-primary"
          disabled={!name.trim() || !url.trim() || (!original && !key.trim())}
          onClick={() => onSave(original?.name ?? null, name, url, key, proxyMode)}
        >
          保存
        </AuroraButton>
      </div>
    </ModalShell>
  )
}

export function ConfirmModal({
  title,
  message,
  onCancel,
  onConfirm,
}: {
  title: string
  message: string
  onCancel: () => void
  onConfirm: () => void
}) {
  return (
    <ModalShell title={title} onClose={onCancel}>
      <p className="confirm-message">{message}</p>
      <div className="modal-actions">
        <button className="btn btn-ghost" onClick={onCancel}>
          取消
        </button>
        <button className="btn btn-danger-solid" onClick={onConfirm}>
          确认删除
        </button>
      </div>
    </ModalShell>
  )
}
