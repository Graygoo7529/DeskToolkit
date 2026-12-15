import { useCallback, useEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { AuroraButton, PointerSortable } from '@desktoolkit/ui'
import type { VaultRecord } from '../types'
import * as api from '../api'
import Icon from './Icon'
import { ModalShell } from './Modals'
import type { Toast } from './Toasts'

const SCENARIO_PRESETS = [
  '通用开发',
  '备用中转',
  '搜索 / RAG',
  '多模态 / 语音',
  'MCP / 工具',
  'Webhook / 内网',
] as const

function hostPreview(raw: string): string {
  if (!raw.trim()) return '仅密钥记录'
  try {
    return new URL(raw).host
  } catch {
    return raw
  }
}

function formatUpdated(sec: number): string {
  if (!sec) return '刚刚记录'
  return new Date(sec * 1000).toLocaleString('zh-CN', { hour12: false })
}

function VaultRecordModal({
  original,
  onClose,
  onSaved,
  onDeleted,
}: {
  original: VaultRecord | null
  onClose: () => void
  onSaved: (records: VaultRecord[], savedName: string) => void
  onDeleted?: (records: VaultRecord[]) => void
}) {
  const [name, setName] = useState(original?.name ?? '')
  const [scenario, setScenario] = useState(original?.scenario ?? '通用开发')
  const [url, setUrl] = useState(original?.url ?? '')
  const [envKey, setEnvKey] = useState(original?.env_key ?? '')
  const [key, setKey] = useState('')
  const [keyTouched, setKeyTouched] = useState(!original)
  const [showKey, setShowKey] = useState(false)
  const [keyLoading, setKeyLoading] = useState(false)
  const [notes, setNotes] = useState(original?.notes ?? '')
  const [saving, setSaving] = useState(false)
  const [confirmDelete, setConfirmDelete] = useState(false)
  const [error, setError] = useState('')

  const revealExistingKey = async () => {
    if (showKey) {
      setShowKey(false)
      return
    }
    if (!original || !original.has_key || keyTouched) {
      setShowKey(true)
      return
    }
    setKeyLoading(true)
    setError('')
    try {
      const secret = await api.getVaultRecordKey(original.id)
      setKey(secret)
      setKeyTouched(true)
      setShowKey(true)
    } catch (e) {
      setError(String(e))
    } finally {
      setKeyLoading(false)
    }
  }

  const handleSave = async () => {
    if (!name.trim()) {
      setError('记录名称不能为空')
      return
    }
    setSaving(true)
    setError('')
    try {
      const next = await api.saveVaultRecord({
        id: original?.id ?? null,
        name: name.trim(),
        url: url.trim(),
        key,
        keepExistingKey: Boolean(original && !keyTouched),
        envKey: envKey.trim(),
        scenario: scenario.trim(),
        notes,
      })
      onSaved(next, name.trim())
      onClose()
    } catch (e) {
      setError(String(e))
    } finally {
      setSaving(false)
    }
  }

  const handleDelete = async () => {
    if (!original || !onDeleted) return
    setSaving(true)
    setError('')
    try {
      const next = await api.deleteVaultRecord(original.id)
      onDeleted(next)
      onClose()
    } catch (e) {
      setError(String(e))
    } finally {
      setSaving(false)
    }
  }

  return (
    <ModalShell
      title={original ? '编辑密钥备忘' : '新增密钥备忘'}
      onClose={() => !saving && onClose()}
    >
      <fieldset disabled={saving}>
        <div className="field-grid">
          <label className="field">
            <span>名称 / 服务标识</span>
            <input
              autoFocus
              aria-label="备忘名称"
              value={name}
              onChange={(e) => setName(e.target.value)}
              placeholder="例如 Tavily Search / OpenRouter 备用"
            />
          </label>
          <label className="field">
            <span>使用场景标签</span>
            <input
              aria-label="使用场景"
              value={scenario}
              onChange={(e) => setScenario(e.target.value)}
              placeholder="例如 搜索 / RAG"
            />
          </label>
        </div>

        <div className="vault-preset-row" aria-label="快捷场景预设">
          {SCENARIO_PRESETS.map((preset) => (
            <button
              key={preset}
              type="button"
              className={`vault-preset-chip${scenario === preset ? ' is-active' : ''}`}
              onClick={() => setScenario(preset)}
            >
              {preset}
            </button>
          ))}
        </div>

        <div className="field-grid">
          <label className="field">
            <span>接口地址 / Base URL（可选，零探测）</span>
            <input
              aria-label="备忘 URL"
              value={url}
              onChange={(e) => setUrl(e.target.value)}
              placeholder="https://api.example.com/v1"
            />
          </label>
          <label className="field">
            <span>环境变量名（可选，供复制 .env）</span>
            <input
              aria-label="环境变量名"
              className="mono"
              value={envKey}
              onChange={(e) => setEnvKey(e.target.value)}
              placeholder="例如 TAVILY_API_KEY"
            />
          </label>
        </div>

        <label className="field">
          <span>API Key / Token / 密钥</span>
          <div className="input-with-btn">
            <input
              aria-label="备忘 Key"
              type={showKey ? 'text' : 'password'}
              value={key}
              onChange={(e) => {
                setKey(e.target.value)
                setKeyTouched(true)
              }}
              placeholder={
                original?.has_key && !keyTouched
                  ? `已保存 (${original.key_masked})，留空保持不变`
                  : 'sk-... / tvly-... / Bearer Token'
              }
            />
            <button
              type="button"
              className="btn btn-ghost"
              disabled={keyLoading}
              onClick={() => void revealExistingKey()}
            >
              {keyLoading ? '读取中…' : showKey ? '隐藏' : '显示'}
            </button>
          </div>
        </label>

        <label className="field">
          <span>使用场景注释与调用备忘</span>
          <textarea
            aria-label="使用场景注释"
            rows={4}
            value={notes}
            onChange={(e) => setNotes(e.target.value)}
            placeholder="记录适用项目、环境变量名（如 TAVILY_API_KEY）、可用模型、速率限制或到期提醒…"
          />
        </label>

        {error && (
          <p className="form-error" role="alert">
            {error}
          </p>
        )}

        <div className="modal-actions api-modal-actions">
          {original && onDeleted && (
            <div className="modal-delete">
              {confirmDelete ? (
                <div className="delete-confirm">
                  <span>确认删除此记录？</span>
                  <button
                    type="button"
                    className="btn btn-danger-solid"
                    onClick={() => void handleDelete()}
                  >
                    确认删除
                  </button>
                  <button
                    type="button"
                    className="btn btn-ghost"
                    onClick={() => setConfirmDelete(false)}
                  >
                    取消
                  </button>
                </div>
              ) : (
                <button
                  type="button"
                  className="text-btn danger"
                  onClick={() => setConfirmDelete(true)}
                >
                  删除记录
                </button>
              )}
            </div>
          )}
          <div className="modal-actions-spacer" />
          <button type="button" className="btn btn-ghost" onClick={onClose}>
            取消
          </button>
          <AuroraButton
            type="button"
            className="btn btn-primary"
            onClick={() => void handleSave()}
          >
            保存备忘
          </AuroraButton>
        </div>
      </fieldset>
    </ModalShell>
  )
}

export default function VaultPanel({
  visible,
  pushToast,
}: {
  visible: boolean
  pushToast: (kind: Toast['kind'], text: string) => void
}) {
  const [records, setRecords] = useState<VaultRecord[]>([])
  const [loaded, setLoaded] = useState(false)
  const [selectedId, setSelectedId] = useState<string>('')
  const [query, setQuery] = useState('')
  const [scenarioFilter, setScenarioFilter] = useState<string>('all')
  const [editing, setEditing] = useState<'new' | VaultRecord | null>(null)
  const [revealedKey, setRevealedKey] = useState<string | null>(null)
  const [keyBusy, setKeyBusy] = useState(false)
  const [copiedField, setCopiedField] = useState<'key' | 'url' | 'env' | null>(null)
  const copyTimer = useRef<number>()

  const loadRecords = useCallback(async () => {
    try {
      const list = await api.getVaultRecords()
      setRecords(list)
      setSelectedId((prev) =>
        list.some((r) => r.id === prev) ? prev : list[0]?.id ?? '',
      )
    } catch (e) {
      pushToast('error', String(e))
    } finally {
      setLoaded(true)
    }
  }, [pushToast])

  useEffect(() => {
    if (visible && !loaded) {
      void loadRecords()
    }
  }, [visible, loaded, loadRecords])

  useEffect(() => {
    setRevealedKey(null)
    setCopiedField(null)
  }, [selectedId])

  useEffect(() => {
    const hide = () => setRevealedKey(null)
    window.addEventListener('blur', hide)
    return () => {
      window.clearTimeout(copyTimer.current)
      window.removeEventListener('blur', hide)
    }
  }, [])

  const scenarios = useMemo(() => {
    const set = new Set<string>()
    for (const r of records) {
      if (r.scenario.trim()) set.add(r.scenario.trim())
    }
    return Array.from(set)
  }, [records])

  const filtered = useMemo(() => {
    const q = query.trim().toLowerCase()
    return records.filter((r) => {
      if (scenarioFilter !== 'all' && r.scenario.trim() !== scenarioFilter) {
        return false
      }
      if (!q) return true
      return (
        r.name.toLowerCase().includes(q) ||
        r.url.toLowerCase().includes(q) ||
        (r.env_key ?? '').toLowerCase().includes(q) ||
        r.scenario.toLowerCase().includes(q) ||
        r.notes.toLowerCase().includes(q)
      )
    })
  }, [records, query, scenarioFilter])

  const current = useMemo(
    () =>
      filtered.find((r) => r.id === selectedId) ??
      records.find((r) => r.id === selectedId) ??
      filtered[0] ??
      null,
    [filtered, records, selectedId],
  )

  const markCopied = (field: 'key' | 'url' | 'env') => {
    setCopiedField(field)
    window.clearTimeout(copyTimer.current)
    copyTimer.current = window.setTimeout(() => setCopiedField(null), 1800)
  }

  const copyText = async (text: string, label: string, field?: 'key' | 'url' | 'env') => {
    await navigator.clipboard.writeText(text)
    if (field) markCopied(field)
    pushToast('success', label)
  }

  const handleToggleRevealKey = async (record: VaultRecord) => {
    if (revealedKey !== null) {
      setRevealedKey(null)
      return
    }
    if (!record.has_key || keyBusy) return
    setKeyBusy(true)
    try {
      const secret = await api.getVaultRecordKey(record.id)
      setRevealedKey(secret)
      try {
        await copyText(secret, `已显示并复制「${record.name}」Key`, 'key')
      } catch {
        /* 剪贴板异常不阻塞展示 */
      }
    } catch (e) {
      pushToast('error', String(e))
    } finally {
      setKeyBusy(false)
    }
  }

  const handleCopyKey = async (record: VaultRecord) => {
    if (!record.has_key || keyBusy) return
    setKeyBusy(true)
    try {
      const secret = await api.getVaultRecordKey(record.id)
      await copyText(secret, `已复制「${record.name}」Key`, 'key')
    } catch (e) {
      pushToast('error', String(e))
    } finally {
      setKeyBusy(false)
    }
  }

  const handleCopyEnvSnippet = async (record: VaultRecord) => {
    setKeyBusy(true)
    try {
      const secret = record.has_key ? await api.getVaultRecordKey(record.id) : ''
      const customEnv = (record.env_key ?? '').trim()
      const prefix =
        record.name
          .trim()
          .toUpperCase()
          .replace(/[^A-Z0-9]+/g, '_')
          .replace(/^_+|_+$/g, '') || 'SERVICE'
      const keyVarName = customEnv || `${prefix}_API_KEY`
      const urlVarName = customEnv
        ? /^(.*)_(API_KEY|KEY|TOKEN)$/i.test(customEnv)
          ? customEnv.replace(/_(API_KEY|KEY|TOKEN)$/i, '_BASE_URL')
          : `${customEnv}_BASE_URL`
        : `${prefix}_BASE_URL`
      const lines: string[] = []
      if (record.url) lines.push(`${urlVarName}="${record.url}"`)
      if (secret) lines.push(`${keyVarName}="${secret}"`)
      await copyText(lines.join('\n'), `已复制 .env 片段（${keyVarName}）`, 'env')
    } catch (e) {
      pushToast('error', String(e))
    } finally {
      setKeyBusy(false)
    }
  }

  const handleReorder = async (ids: string[]) => {
    if (query.trim() || scenarioFilter !== 'all') return
    const map = new Map(records.map((r) => [r.id, r]))
    const optimistic = ids.map((id) => map.get(id)!).filter(Boolean)
    setRecords(optimistic)
    try {
      setRecords(await api.reorderVaultRecords(ids))
    } catch (e) {
      pushToast('error', String(e))
      void loadRecords()
    }
  }

  return (
    <div className="api-panel vault-panel">
      <div className="api-workspace vault-workspace">
        <aside className="api-accounts vault-sidebar" aria-label="密钥备忘列表">
          <div className="api-list-head">
            <strong>
              密钥备忘
              <span className="count tabular-nums">{records.length}</span>
            </strong>
            <div className="api-list-head-actions">
              <button
                className="icon-btn add-btn aurora-sheath-hover"
                aria-label="新增密钥备忘"
                title="新增密钥备忘"
                onClick={() => setEditing('new')}
              >
                <Icon name="plus" size={16} />
              </button>
            </div>
          </div>

          <div className="search-box luminous-float-box">
            <Icon name="search" size={14} />
            <input
              aria-label="搜索密钥备忘"
              value={query}
              onChange={(e) => setQuery(e.target.value)}
              placeholder="搜索名称、URL、场景或注释…"
            />
            {query && (
              <button
                className="icon-btn"
                aria-label="清除备忘搜索"
                onClick={() => setQuery('')}
              >
                <Icon name="close" size={12} />
              </button>
            )}
          </div>

          {scenarios.length > 0 && (
            <div className="vault-filter-pills" role="group" aria-label="按使用场景筛选">
              <button
                type="button"
                className={scenarioFilter === 'all' ? 'is-active' : ''}
                onClick={() => setScenarioFilter('all')}
              >
                全部
              </button>
              {scenarios.map((sc) => (
                <button
                  key={sc}
                  type="button"
                  className={scenarioFilter === sc ? 'is-active' : ''}
                  onClick={() => setScenarioFilter(sc === scenarioFilter ? 'all' : sc)}
                >
                  {sc}
                </button>
              ))}
            </div>
          )}

          {filtered.length === 0 ? (
            <div className="empty">
              <strong>{records.length === 0 ? '尚无密钥备忘' : '没有匹配的记录'}</strong>
              <span>
                {records.length === 0
                  ? '集中记录不需自动探测的各类 API URL、Key 与使用场景说明'
                  : '尝试切换场景标签或清空搜索词'}
              </span>
            </div>
          ) : (
            <div className="api-list">
              <PointerSortable
                items={filtered}
                getKey={(item) => item.id}
                label={(item) => item.name}
                disabled={Boolean(query.trim()) || scenarioFilter !== 'all'}
                className="api-list-sortable"
                onReorder={(ids) => void handleReorder(ids)}
                render={(item) => (
                  <div
                    style={{ '--provider-color': item.color || '#A7B8EF' } as CSSProperties}
                    className={`vault-row-wrap${current?.id === item.id ? ' active aurora-sheath-calm' : ' aurora-sheath-hover'}`}
                  >
                    <button
                      type="button"
                      data-drag-surface
                      className="vault-row-select"
                      onClick={() => setSelectedId(item.id)}
                    >
                      <span className="api-avatar" aria-hidden="true">
                        {item.name.slice(0, 1).toUpperCase()}
                      </span>
                      <span className="api-account-copy">
                        <strong>{item.name}</strong>
                        <small>
                          {item.scenario && (
                            <em className="vault-inline-scenario">{item.scenario}</em>
                          )}
                          <span>{hostPreview(item.url)}</span>
                        </small>
                      </span>
                    </button>
                    {item.has_key && (
                      <button
                        type="button"
                        className="icon-btn vault-quick-copy"
                        aria-label={`快速复制 ${item.name} Key`}
                        title="直接复制 Key"
                        onClick={() => void handleCopyKey(item)}
                      >
                        <Icon name="copy" size={14} />
                      </button>
                    )}
                  </div>
                )}
              />
            </div>
          )}
        </aside>

        <section className="api-detail vault-detail" aria-label="密钥备忘详情">
          {!current ? (
            <div className="api-empty">
              <span className="kimi-monogram">✦</span>
              <h3>纯本地 API 密钥与接口备忘录</h3>
              <p>
                专用于静默归档各类第三方服务 URL、API Key 与使用场景注释，零网络探测请求。
              </p>
              <AuroraButton
                className="btn btn-primary"
                onClick={() => setEditing('new')}
              >
                <Icon name="plus" size={15} />
                新增第一条备忘
              </AuroraButton>
            </div>
          ) : (
            <div
              className="vault-detail-body"
              style={{ '--provider-color': current.color || '#A7B8EF' } as CSSProperties}
            >
              <header className="api-detail-head vault-detail-head">
                <div className="vault-title-group">
                  <div className="vault-hero-top">
                    <span className="eyebrow">STATIC KEY & ENDPOINT MEMO · 零网络探测</span>
                    {current.scenario && (
                      <span className="vault-scenario-pill">{current.scenario}</span>
                    )}
                    {current.env_key && (
                      <span className="vault-env-pill mono">{current.env_key}</span>
                    )}
                  </div>
                  <h3>{current.name}</h3>
                </div>
                <div className="api-detail-actions">
                  {(current.url || current.has_key) && (
                    <button
                      type="button"
                      className="btn btn-ghost"
                      disabled={keyBusy}
                      title="复制为 .env 环境变量键值对"
                      onClick={() => void handleCopyEnvSnippet(current)}
                    >
                      <Icon name={copiedField === 'env' ? 'check' : 'copy'} size={13.5} />
                      {copiedField === 'env' ? '已复制 .env' : '复制 .env'}
                    </button>
                  )}
                  <AuroraButton
                    type="button"
                    flowing={false}
                    className="btn btn-ghost"
                    onClick={() => setEditing(current)}
                  >
                    <Icon name="edit" size={13.5} />
                    编辑
                  </AuroraButton>
                </div>
              </header>

              <div className="vault-credentials-grid">
                <div className="vault-field-card">
                  <div className="vault-field-head">
                    <span>
                      <Icon name="globe" size={14} />
                      接口地址 / URL
                    </span>
                    {current.url && (
                      <div className="vault-field-actions">
                        <button
                          type="button"
                          className="text-btn"
                          onClick={() =>
                            void copyText(current.url, '已复制接口 URL', 'url')
                          }
                        >
                          {copiedField === 'url' ? '✓ 已复制' : '复制 URL'}
                        </button>
                        {/^https?:\/\//i.test(current.url) && (
                          <button
                            type="button"
                            className="text-btn"
                            onClick={() => void api.openExternalUrl(current.url)}
                          >
                            打开 ↗
                          </button>
                        )}
                      </div>
                    )}
                  </div>
                  <div className="vault-well mono">
                    {current.url ? (
                      <span className="vault-selectable">{current.url}</span>
                    ) : (
                      <span className="dim">未记录 URL</span>
                    )}
                  </div>
                </div>

                <div className="vault-field-card">
                  <div className="vault-field-head">
                    <span>
                      <Icon name="key" size={14} />
                      API Key / Token
                    </span>
                    {current.has_key && (
                      <div className="vault-field-actions">
                        <button
                          type="button"
                          className="icon-btn"
                          aria-label={revealedKey === null ? '显示备忘密钥' : '隐藏备忘密钥'}
                          title={revealedKey === null ? '显示并顺带复制 Key' : '隐藏 Key'}
                          disabled={keyBusy}
                          onClick={() => void handleToggleRevealKey(current)}
                        >
                          <Icon name={revealedKey === null ? 'eye' : 'hide'} size={14.5} />
                        </button>
                      </div>
                    )}
                  </div>
                  <div className="vault-well vault-key-well mono">
                    <span
                      data-testid="vault-key-value"
                      className={`vault-selectable ${revealedKey === null ? 'is-masked' : ''}`}
                    >
                      {!current.has_key
                        ? '未记录密钥'
                        : revealedKey === null
                          ? current.key_masked
                          : Array.from(revealedKey).map((ch, idx) => (
                              <span
                                key={idx}
                                className={
                                  /\d/.test(ch)
                                    ? 'vk-digit'
                                    : /[A-Za-z]/.test(ch)
                                      ? 'vk-alpha'
                                      : 'vk-symbol'
                                }
                              >
                                {ch}
                              </span>
                            ))}
                    </span>
                    {current.has_key && (
                      <AuroraButton
                        type="button"
                        className={`btn vault-copy-key-btn${copiedField === 'key' ? ' btn-applied' : ' btn-primary'}`}
                        disabled={keyBusy}
                        onClick={() => void handleCopyKey(current)}
                      >
                        <Icon name={copiedField === 'key' ? 'check' : 'copy'} size={13.5} />
                        {copiedField === 'key' ? '已复制' : '复制 Key'}
                      </AuroraButton>
                    )}
                  </div>
                </div>
              </div>

              <section className="vault-notes-section" aria-label="使用场景与注释">
                <div className="vault-field-head">
                  <span>
                    <Icon name="bookmark" size={14} />
                    使用场景与详细注释
                  </span>
                  <button
                    type="button"
                    className="text-btn"
                    onClick={() => setEditing(current)}
                  >
                    编辑注释
                  </button>
                </div>
                {current.notes.trim() ? (
                  <div className="vault-notes-box vault-selectable">{current.notes}</div>
                ) : (
                  <div className="vault-notes-empty">
                    尚未填写场景注释。可点击「编辑注释」补充适用项目、模型列表、环境变量名或额度备注。
                  </div>
                )}
              </section>

              <footer className="vault-meta-footer tabular-nums">
                <span>最后更新于 {formatUpdated(current.updated_at)}</span>
                <span>本地保存于 vault.toml · 不发起网络探测</span>
              </footer>
            </div>
          )}
        </section>
      </div>

      {editing && (
        <VaultRecordModal
          original={editing === 'new' ? null : editing}
          onClose={() => setEditing(null)}
          onSaved={(next, savedName) => {
            setRecords(next)
            const matched = next.find((r) => r.name === savedName) ?? next[next.length - 1]
            if (matched) setSelectedId(matched.id)
            setRevealedKey(null)
            pushToast('success', `已保存密钥备忘「${savedName}」`)
          }}
          onDeleted={(next) => {
            setRecords(next)
            setSelectedId(next[0]?.id ?? '')
            setRevealedKey(null)
            pushToast('success', '密钥备忘已删除')
          }}
        />
      )}
    </div>
  )
}
