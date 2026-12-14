import { useEffect, useRef, useState } from 'react'
import { AuroraButton, Segmented } from '@desktoolkit/ui'
import { open } from '@tauri-apps/plugin-dialog'
import type { ClaudeHome, ClaudeProvider, ProxyMode } from '../types'
import Icon from './Icon'
import { ModalShell } from './Modals'

export function ClaudeHomeModal({
  original,
  onClose,
  onSave,
}: {
  original: ClaudeHome | null
  onClose: () => void
  onSave: (originalName: string | null, name: string, location: string) => void
}) {
  const [name, setName] = useState(original?.name ?? '')
  const [location, setLocation] = useState(original?.location ?? '')

  const pickDir = async () => {
    try {
      const dir = await open({ directory: true, title: '选择 Claude 配置目录' })
      if (typeof dir === 'string') setLocation(dir)
    } catch {
      /* 用户取消 */
    }
  }

  return (
    <ModalShell title={original ? '编辑 Claude 配置' : '添加 Claude 配置'} onClose={onClose}>
      <label className="field">
        <span>名称</span>
        <input
          autoFocus
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="例如 tokenadvent"
        />
      </label>
      <label className="field">
        <span>配置目录</span>
        <div className="input-with-btn">
          <input
            value={location}
            onChange={(e) => setLocation(e.target.value)}
            placeholder="例如 D:\ClaudeData"
          />
          <button className="btn btn-ghost" onClick={pickDir}>
            浏览…
          </button>
        </div>
        <small className="field-hint">面板会读取或创建该目录下的 settings.json。</small>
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

export function ClaudeProviderModal({
  original,
  onClose,
  onSave,
  onLoadKey,
}: {
  original: ClaudeProvider | null
  onClose: () => void
  onSave: (
    originalName: string | null,
    name: string,
    url: string,
    token: string,
    proxyMode: ProxyMode,
  ) => void
  onLoadKey?: (name: string) => Promise<string>
}) {
  const [name, setName] = useState(original?.name ?? '')
  const [url, setUrl] = useState(original?.url ?? '')
  const [token, setToken] = useState('')
  const [showToken, setShowToken] = useState(false)
  const [keyLoading, setKeyLoading] = useState(false)
  const [copiedKey, setCopiedKey] = useState(false)
  const [proxyMode, setProxyMode] = useState<ProxyMode>(original?.proxy_mode ?? 'global')
  const dirtyTokenRef = useRef(false)

  useEffect(() => {
    if (!original || !onLoadKey) return
    let active = true
    setKeyLoading(true)
    void onLoadKey(original.name)
      .then((loaded) => {
        if (active && typeof loaded === 'string' && !dirtyTokenRef.current) {
          setToken(loaded)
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

  const copyToken = async () => {
    if (!token) return
    try {
      await navigator.clipboard.writeText(token)
      setCopiedKey(true)
      window.setTimeout(() => setCopiedKey(false), 1500)
    } catch {
      /* noop */
    }
  }

  return (
    <ModalShell title={original ? '编辑 Claude 中转站' : '添加 Claude 中转站'} onClose={onClose}>
      <label className="field">
        <span>名称</span>
        <input
          autoFocus
          value={name}
          onChange={(e) => setName(e.target.value)}
          placeholder="例如 TokenAdvent"
        />
      </label>
      <label className="field">
        <span>ANTHROPIC_BASE_URL</span>
        <input
          value={url}
          onChange={(e) => setUrl(e.target.value)}
          placeholder="https://api.example.com"
        />
      </label>
      <label className="field">
        <span>ANTHROPIC_AUTH_TOKEN</span>
        <div className="input-with-btn">
          <input
            aria-label="ANTHROPIC_AUTH_TOKEN"
            type={showToken ? 'text' : 'password'}
            autoComplete="off"
            value={token}
            onChange={(e) => {
              dirtyTokenRef.current = true
              setToken(e.target.value)
            }}
            placeholder={
              keyLoading
                ? '正在读取已配置 Token…'
                : original
                  ? '留空则保留当前 Token'
                  : '输入 Bearer Token'
            }
          />
          {token && (
            <button
              type="button"
              className="btn btn-ghost"
              aria-label="复制 Auth Token"
              title="复制 Auth Token"
              onClick={() => void copyToken()}
            >
              <Icon name={copiedKey ? 'check' : 'copy'} size={14} />
            </button>
          )}
          <button
            type="button"
            className="btn btn-ghost"
            onClick={() => setShowToken((shown) => !shown)}
          >
            {showToken ? '隐藏' : '显示'}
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
          控制连接测试、模型发现与额度查询是否走地区代理；不影响写入 settings.json 的环境变量。
        </small>
      </div>

      <div className="modal-actions">
        <button className="btn btn-ghost" onClick={onClose}>
          取消
        </button>
        <AuroraButton
          className="btn btn-primary"
          disabled={!name.trim() || !url.trim() || (!original && !token.trim())}
          onClick={() => onSave(original?.name ?? null, name, url, token, proxyMode)}
        >
          保存
        </AuroraButton>
      </div>
    </ModalShell>
  )
}
