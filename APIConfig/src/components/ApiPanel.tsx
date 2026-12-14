import { useEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { AuroraButton, Segmented } from '@desktoolkit/ui'
import type {
  ApiAccount,
  ApiEndpoint,
  ApiProbeProfile,
  ApiProbeResult,
  ApiProtocol,
  ProbeResult,
  ProxyMode,
  QuotaInput,
} from '../types'
import * as api from '../api'
import Icon from './Icon'
import { ModalShell } from './Modals'
import SortableList from './SortableList'
import QuotaPanel from './QuotaPanel'
import QuotaSettingsEditor, { quotaInput } from './QuotaSettingsEditor'

const protocolLabels: Record<ApiProtocol, string> = {
  openai: 'OpenAI',
  openai_responses: 'Responses',
  anthropic: 'Anthropic',
  genai: 'GenAI',
}
const protocolDefaults: Record<ApiProtocol, string> = {
  openai: 'https://…/v1',
  openai_responses: 'https://…/v1',
  anthropic: 'https://…/apps/anthropic',
  genai: 'https://opencode.ai/inference/go/google/v1beta',
}
const makeEndpoint = (protocol: ApiProtocol, url = ''): ApiEndpoint => ({
  protocol,
  url,
  auth_mode: 'auto',
})
function normalizeAccount(raw: ApiAccount): ApiAccount {
  const endpoints = raw.endpoints?.length ? raw.endpoints : [makeEndpoint('openai', raw.url)]
  const quota = quotaInput(raw.quota)
  return {
    ...raw,
    endpoints,
    quota,
    console_url: raw.console_url ?? '',
    proxy_mode: raw.proxy_mode ?? 'global',
  }
}
function normalizeProbe(raw: ApiProbeResult): ApiProbeResult {
  return { ...raw, model_sets: raw.model_sets ?? [] }
}

function ApiAccountModal({
  original,
  profiles,
  onClose,
  onSave,
  onDelete,
  onRevealKey,
}: {
  original: ApiAccount | null
  profiles: ApiProbeProfile[]
  onClose: () => void
  onSave: (
    original: string | null,
    name: string,
    kind: 'subscription' | 'direct',
    endpoints: ApiEndpoint[],
    quota: QuotaInput,
    key: string,
    consoleUrl: string,
    proxyMode: ProxyMode,
  ) => Promise<void>
  onDelete?: () => Promise<void>
  onRevealKey: (id: string) => Promise<string>
}) {
  const [name, setName] = useState(original?.name ?? '')
  const [kind, setKind] = useState<'subscription' | 'direct'>(original?.kind ?? 'direct')
  const [endpoints, setEndpoints] = useState<ApiEndpoint[]>(
    original?.endpoints?.length ? original.endpoints : [makeEndpoint('openai')],
  )
  const [quota, setQuota] = useState<QuotaInput>(() => quotaInput(original?.quota))
  const [consoleUrl, setConsoleUrl] = useState(original?.console_url ?? '')
  const [proxyMode, setProxyMode] = useState<ProxyMode>(original?.proxy_mode ?? 'global')
  const [key, setKey] = useState('')
  const [showKey, setShowKey] = useState(false)
  const [keyLoading, setKeyLoading] = useState(false)
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState('')
  const [confirmDelete, setConfirmDelete] = useState(false)

  const revealKey = async () => {
    if (showKey) {
      setShowKey(false)
      return
    }
    if (!original || key) {
      setShowKey(true)
      return
    }
    setKeyLoading(true)
    setError('')
    try {
      setKey(await onRevealKey(original.id))
      setShowKey(true)
    } catch (e) {
      setError(String(e))
    } finally {
      setKeyLoading(false)
    }
  }

  const save = async () => {
    setSaving(true)
    setError('')
    try {
      await onSave(
        original?.name ?? null,
        name,
        kind,
        endpoints.filter((e) => e.url.trim()),
        quota,
        key,
        consoleUrl,
        proxyMode,
      )
      onClose()
    } catch (e) {
      setError(String(e))
    } finally {
      setSaving(false)
    }
  }

  const updateEndpoint = (index: number, patch: Partial<ApiEndpoint>) =>
    setEndpoints((old) => old.map((item, i) => (i === index ? { ...item, ...patch } : item)))

  return (
    <ModalShell title={original ? '编辑 API 账号' : '添加 API 账号'} onClose={() => !saving && onClose()}>
      <fieldset disabled={saving}>
        <label className="field">
          <span>账号名称</span>
          <input
            autoFocus
            value={name}
            onChange={(e) => setName(e.target.value)}
            placeholder="例如 Token Plan / DeepSeek"
          />
        </label>
        <div className="field">
          <span>账号类型</span>
          <div className="segmented-control" role="group" aria-label="账号类型">
            <button
              type="button"
              className={kind === 'subscription' ? 'active' : ''}
              aria-pressed={kind === 'subscription'}
              onClick={() => setKind('subscription')}
            >
              订阅
            </button>
            <button
              type="button"
              className={kind === 'direct' ? 'active' : ''}
              aria-pressed={kind === 'direct'}
              onClick={() => setKind('direct')}
            >
              直连
            </button>
          </div>
          <small className="field-hint">
            {kind === 'subscription'
              ? '显示周期额度、窗口额度和会员信息。'
              : '显示余额或服务商提供的账户额度。'}
          </small>
        </div>
        <div className="field">
          <span>接口协议</span>
          <div className="api-endpoint-editor">
            {endpoints.map((endpoint, index) => (
              <div className="api-endpoint-row" key={index}>
                <select
                  value={endpoint.protocol}
                  onChange={(e) => updateEndpoint(index, { protocol: e.target.value as ApiProtocol })}
                >
                  {(Object.keys(protocolLabels) as ApiProtocol[]).map((protocol) => (
                    <option key={protocol} value={protocol}>
                      {protocolLabels[protocol]}
                    </option>
                  ))}
                </select>
                <input
                  value={endpoint.url}
                  onChange={(e) => updateEndpoint(index, { url: e.target.value })}
                  placeholder={protocolDefaults[endpoint.protocol]}
                />
                <select
                  value={endpoint.auth_mode}
                  aria-label={`${protocolLabels[endpoint.protocol]} 认证`}
                  onChange={(e) =>
                    updateEndpoint(index, { auth_mode: e.target.value as ApiEndpoint['auth_mode'] })
                  }
                >
                  <option value="auto">自动</option>
                  <option value="none">无认证</option>
                </select>
                {endpoints.length > 1 && (
                  <button
                    type="button"
                    className="icon-btn"
                    aria-label={`移除${protocolLabels[endpoint.protocol]}协议`}
                    onClick={() => setEndpoints((old) => old.filter((_, i) => i !== index))}
                  >
                    <Icon name="close" size={14} />
                  </button>
                )}
              </div>
            ))}
          </div>
          <button
            type="button"
            className="text-btn"
            onClick={() => setEndpoints((old) => [...old, makeEndpoint('anthropic')])}
          >
            <Icon name="plus" size={13} />
            添加协议地址
          </button>
          <small className="field-hint">
            自动按协议选择认证头：OpenAI 系用 Bearer，Anthropic 用 x-api-key，GenAI 用 x-goog-api-key。
          </small>
        </div>
        <label className="field">
          <span>API Key</span>
          <div className="input-with-btn">
            <input
              aria-label="API Key"
              type={showKey ? 'text' : 'password'}
              autoComplete="off"
              value={key}
              onChange={(e) => setKey(e.target.value)}
              placeholder={original ? '点击显示读取当前 Key，或留空保留' : '输入 API Key'}
            />
            <button
              type="button"
              className="btn btn-ghost"
              disabled={keyLoading}
              onClick={() => void revealKey()}
            >
              {keyLoading ? '读取中…' : showKey ? '隐藏' : '显示'}
            </button>
          </div>
        </label>
        <label className="field">
          <span>控制台地址</span>
          <input
            value={consoleUrl}
            onChange={(e) => setConsoleUrl(e.target.value)}
            placeholder="可选，例如 https://…/console"
          />
        </label>
        <div className="field">
          <span>查询探测地区代理</span>
          <Segmented
            ariaLabel="API 账号地区代理策略"
            value={proxyMode}
            onChange={setProxyMode}
            options={[
              { value: 'global', label: '跟随全局' },
              { value: 'on', label: '启用代理' },
              { value: 'off', label: '强制直连' },
            ]}
          />
          <small className="field-hint">
            独立控制此账号的模型探测、可用性检测与额度请求是否启用地区代理。
          </small>
        </div>
        <QuotaSettingsEditor value={quota} profiles={profiles} kind={kind} onChange={setQuota} />
      </fieldset>
      {error && (
        <p className="form-error" role="alert">
          {error}
        </p>
      )}
      <div className="modal-actions api-modal-actions">
        {onDelete &&
          (confirmDelete ? (
            <span className="delete-confirm">
              <span>确认删除此账号？</span>
              <button className="text-btn danger" disabled={saving} onClick={() => void onDelete()}>
                确认删除
              </button>
            </span>
          ) : (
            <button
              className="text-btn danger modal-delete"
              disabled={saving}
              onClick={() => setConfirmDelete(true)}
            >
              删除账号
            </button>
          ))}
        <span className="modal-actions-spacer" />
        <button className="btn btn-ghost" disabled={saving} onClick={onClose}>
          取消
        </button>
        <AuroraButton
          className="btn btn-primary"
          disabled={
            saving ||
            !name.trim() ||
            !endpoints.some((e) => e.url.trim()) ||
            (!original && !key.trim())
          }
          onClick={() => void save()}
        >
          {saving ? '保存中…' : '保存'}
        </AuroraButton>
      </div>
    </ModalShell>
  )
}

function statusOf(account: ApiAccount, result?: ApiProbeResult, refreshing?: boolean, error?: string) {
  if (!account.configured) return 'unconfigured'
  if (refreshing) return 'pending'
  if (error) return 'error'
  const status = result?.model_sets[0]?.result.status
  return status === 'ok' || status === 'partial' ? 'ok' : status === 'error' ? 'error' : 'idle'
}

export default function ApiPanel({
  visible,
  pushToast,
}: {
  visible: boolean
  pushToast: (kind: 'success' | 'error', text: string) => void
}) {
  const [accounts, setAccounts] = useState<ApiAccount[]>([])
  const [profiles, setProfiles] = useState<ApiProbeProfile[]>([])
  const [selectedId, setSelectedId] = useState<string | null>(null)
  const [results, setResults] = useState<Record<string, ApiProbeResult>>({})
  const [errors, setErrors] = useState<Record<string, string>>({})
  const [refreshing, setRefreshing] = useState<Record<string, boolean>>({})
  const [checks, setChecks] = useState<Record<string, ProbeResult>>({})
  const [checkingKey, setCheckingKey] = useState<string | null>(null)
  const [copiedModelId, setCopiedModelId] = useState<string | null>(null)
  const [protocol, setProtocol] = useState<ApiProtocol>('openai')
  const [accountSearch, setAccountSearch] = useState('')
  const [modelSearch, setModelSearch] = useState('')
  const [editing, setEditing] = useState<ApiAccount | null | undefined>(undefined)
  const opening = useRef(false)

  const selected = accounts.find((account) => account.id === selectedId) ?? null
  const result = selected ? results[selected.id] : undefined
  const filteredAccounts = useMemo(
    () =>
      accounts.filter((account) =>
        `${account.name} ${account.url}`.toLowerCase().includes(accountSearch.toLowerCase()),
      ),
    [accounts, accountSearch],
  )
  const activeSet = result?.model_sets.find((set) => set.protocol === protocol)?.result
  const models = activeSet?.models ?? []
  const shownModels = models.filter((item) =>
    `${item.id} ${item.name ?? ''}`.toLowerCase().includes(modelSearch.toLowerCase()),
  )
  const selectedProtocols = selected?.endpoints.map((endpoint) => endpoint.protocol) ?? []
  const selectedProfile = profiles.find((profile) => profile.id === selected?.quota.profile)

  const refreshAccount = async (account: ApiAccount) => {
    if (!account.configured) {
      setErrors((old) => ({ ...old, [account.id]: '请先设置 API Key。' }))
      return
    }
    setRefreshing((old) => ({ ...old, [account.id]: true }))
    setErrors((old) => ({ ...old, [account.id]: '' }))
    try {
      const [rawProbe, profileList] = await Promise.all([
        api.probeApiAccount(account.id),
        api.getApiProbeProfiles(),
      ])
      const next = normalizeProbe(rawProbe)
      setProfiles(profileList)
      setResults((old) => ({ ...old, [account.id]: next }))
      setChecks((old) =>
        Object.fromEntries(Object.entries(old).filter(([key]) => !key.startsWith(`${account.id}:`))),
      )
    } catch (e) {
      setErrors((old) => ({ ...old, [account.id]: String(e) }))
    } finally {
      setRefreshing((old) => ({ ...old, [account.id]: false }))
    }
  }

  const refreshAll = async (list = accounts) => {
    await Promise.all(list.filter((account) => account.configured).map((account) => refreshAccount(account)))
  }

  const load = async (autoRefresh: boolean) => {
    try {
      const [profileList, rawAccounts] = await Promise.all([
        api.getApiProbeProfiles(),
        api.getApiAccounts(),
      ])
      setProfiles(profileList)
      const next = rawAccounts.map((account) => normalizeAccount(account))
      setAccounts(next)
      const current = next.find((account) => account.id === selectedId) ?? next[0] ?? null
      setSelectedId(current?.id ?? null)
      if (autoRefresh) void refreshAll(next)
    } catch (e) {
      pushToast('error', String(e))
    }
  }

  useEffect(() => {
    if (visible && !opening.current) {
      opening.current = true
      void load(true)
    } else if (!visible) opening.current = false
  }, [visible])

  const saveAccount = async (
    original: string | null,
    name: string,
    kind: 'subscription' | 'direct',
    endpoints: ApiEndpoint[],
    quota: QuotaInput,
    key: string,
    consoleUrl: string,
    proxyMode: ProxyMode,
  ) => {
    const next = (
      await api.saveApiAccount(original, name, kind, endpoints, quota, key, consoleUrl, proxyMode)
    ).map((account) => normalizeAccount(account))
    setAccounts(next)
    setProfiles(await api.getApiProbeProfiles().catch(() => profiles))
    const saved = next.find((item) => item.name === name.trim())
    if (saved) {
      setSelectedId(saved.id)
      setResults((old) => {
        const copy = { ...old }
        if (original) delete copy[`api:${original}`]
        delete copy[saved.id]
        return copy
      })
      void refreshAccount(saved)
    }
    pushToast('success', `已保存 API「${name.trim()}」`)
  }

  const remove = async (account: ApiAccount) => {
    const next = (await api.deleteApiAccount(account.name)).map((item) => normalizeAccount(item))
    setAccounts(next)
    setResults((old) => {
      const copy = { ...old }
      delete copy[account.id]
      return copy
    })
    setSelectedId(next[0]?.id ?? null)
    setEditing(undefined)
    pushToast('success', `已移除「${account.name}」`)
  }

  const checkModel = async (model: string) => {
    if (!selected || checkingKey) return
    const key = `${selected.id}:${protocol}:${model}`
    setCheckingKey(key)
    try {
      const checked = await api.checkApiModel(selected.id, model, protocol)
      setChecks((old) => ({ ...old, [key]: checked }))
    } catch (e) {
      setChecks((old) => ({
        ...old,
        [key]: {
          status: 'error',
          message: String(e),
          checked_at: Date.now(),
          latency_ms: 0,
          http_status: null,
          models: [],
          quota: null,
        },
      }))
    } finally {
      setCheckingKey(null)
    }
  }

  const handleModelRowClick = async (modelId: string) => {
    try {
      await navigator.clipboard?.writeText(modelId)
    } catch {
      /* noop */
    }
    setCopiedModelId(modelId)
    pushToast('success', `已复制模型 ID：${modelId}`)
    window.setTimeout(() => setCopiedModelId((cur) => (cur === modelId ? null : cur)), 1500)
    void checkModel(modelId)
  }

  const modelCheckKey = (model: string) => (selected ? `${selected.id}:${protocol}:${model}` : '')
  const selectedBusy = selected ? !!refreshing[selected.id] : false
  const allBusy = Object.values(refreshing).some(Boolean)
  const reorder = (names: string[]) => {
    void api
      .reorderApiAccounts(names)
      .then((next) => setAccounts(next.map((item) => normalizeAccount(item))))
      .catch((e) => pushToast('error', String(e)))
  }
  const openConsole = (url: string) => {
    void api
      .openExternalUrl(url)
      .catch((error) => pushToast('error', `无法打开控制台：${String(error)}`))
  }
  const revealApiKey = (id: string) => api.getApiAccountKey(id)

  return (
    <section className="api-panel">
      <div className="api-workspace">
        <aside className="api-accounts chrome-sidebar">
          <div className="api-list-head">
            <strong>
              账户 <span className="count tabular-nums">{accounts.length}</span>
            </strong>
            <div className="api-list-head-actions">
              <button
                className="icon-btn aurora-sheath-hover"
                aria-label="添加 API"
                title="添加 API"
                onClick={() => setEditing(null)}
              >
                <Icon name="plus" size={16} />
              </button>
              <button
                className="icon-btn aurora-sheath-hover"
                aria-label="刷新全部账号"
                title="刷新全部账号"
                disabled={allBusy}
                onClick={() => void refreshAll()}
              >
                <Icon name="refresh" size={15} />
              </button>
            </div>
          </div>
          <label className="search-box luminous-float-box">
            <Icon name="search" size={14} />
            <input
              aria-label="搜索 API"
              value={accountSearch}
              onChange={(e) => setAccountSearch(e.target.value)}
              placeholder="搜索名称或地址"
            />
          </label>
          <div className="api-list">
            <SortableList
              items={filteredAccounts}
              className="api-list-sortable"
              disabled={!!accountSearch}
              onReorder={reorder}
              render={(account) => {
                const status = statusOf(
                  account,
                  results[account.id],
                  refreshing[account.id],
                  errors[account.id],
                )
                const label =
                  status === 'ok'
                    ? '可用'
                    : status === 'error'
                      ? '异常'
                      : status === 'pending'
                        ? '刷新中'
                        : status === 'unconfigured'
                          ? '未配置'
                          : '待刷新'
                const select = () => {
                  setSelectedId(account.id)
                  setProtocol(account.endpoints[0]?.protocol ?? 'openai')
                  setModelSearch('')
                }
                const proxyMode = account.proxy_mode ?? 'global'
                return (
                  <div
                    data-drag-surface
                    key={account.id}
                    style={{ '--provider-color': account.color } as CSSProperties}
                    className={`api-account aurora-sheath-hover${selectedId === account.id ? ' active aurora-sheath-calm' : ''}`}
                    role="button"
                    tabIndex={0}
                    aria-pressed={selectedId === account.id}
                    onClick={select}
                    onKeyDown={(event) => {
                      if (event.key === 'Enter' || event.key === ' ') {
                        event.preventDefault()
                        select()
                      }
                    }}
                  >
                    <span className="api-avatar">{account.name.slice(0, 1).toUpperCase()}</span>
                    <span className="api-account-copy">
                      <strong>{account.name}</strong>
                      <small>
                        <span className="api-kind-tag">
                          {account.kind === 'subscription' ? 'S' : '↗'}
                        </span>{' '}
                        {account.endpoints
                          .map((endpoint) => protocolLabels[endpoint.protocol])
                          .join(' · ')}
                        {proxyMode !== 'global' && (
                          <span className={`provider-proxy-tag is-${proxyMode}`}>
                            {proxyMode === 'on' ? '代理' : '直连'}
                          </span>
                        )}
                      </small>
                    </span>
                    <span
                      className={`api-account-dot ${status}`}
                      role="img"
                      aria-label={label}
                      title={label}
                    />
                  </div>
                )
              }}
            />
          </div>
        </aside>

        <main className="api-detail">
          {!selected ? (
            <div className="api-empty">
              <div className="kimi-monogram">A</div>
              <h3>建立你的 API 清单</h3>
              <p>集中查看各个服务的额度、模型与可用性。</p>
              <AuroraButton className="btn btn-primary" onClick={() => setEditing(null)}>
                添加 API
                <Icon name="arrow" size={15} />
              </AuroraButton>
            </div>
          ) : (
            <>
              <div className="api-detail-head">
                <div>
                  <span className="eyebrow">
                    API PROBE · {selected.kind === 'subscription' ? '订阅' : '直连'}
                    {selected.proxy_mode && selected.proxy_mode !== 'global'
                      ? ` · ${selected.proxy_mode === 'on' ? '启用代理' : '强制直连'}`
                      : ''}
                  </span>
                  <h3>{selected.name}</h3>
                  <span className="mono dim">{selected.key_masked || '尚未配置 API Key'}</span>
                </div>
                <div className="api-detail-actions">
                  {selected.console_url && (
                    <button
                      className="icon-btn"
                      aria-label="打开控制台"
                      title="打开控制台"
                      onClick={() => openConsole(selected.console_url)}
                    >
                      <Icon name="external" size={16} />
                    </button>
                  )}
                  <AuroraButton
                    className="btn btn-primary"
                    disabled={selectedBusy}
                    onClick={() => void refreshAccount(selected)}
                  >
                    <Icon name="refresh" size={15} />
                    {selectedBusy ? '刷新中…' : '刷新'}
                  </AuroraButton>
                  <button
                    className="icon-btn"
                    aria-label="编辑账号"
                    title="编辑账号"
                    onClick={() => setEditing(selected)}
                  >
                    <Icon name="more" size={17} />
                  </button>
                </div>
              </div>

              {(errors[selected.id] || result?.model_sets[0]?.result.status === 'error') && (
                <div className="inline-error" role="alert">
                  <span>{errors[selected.id] || result?.model_sets[0]?.result.message}</span>
                  <button
                    className="text-btn"
                    disabled={selectedBusy}
                    onClick={() => void refreshAccount(selected)}
                  >
                    重试
                  </button>
                </div>
              )}

              <QuotaPanel
                profile={selectedProfile}
                result={result?.quota}
                color={selected.color}
                loading={selectedBusy}
              />

              <section className="api-models">
                <div className="api-section-head api-model-head">
                  <div>
                    <span className="eyebrow">MODEL DISCOVERY</span>
                    <h4>
                      可用模型 <span className="count tabular-nums">{models.length}</span>
                    </h4>
                  </div>
                  <div className="api-model-tools">
                    <div className="protocol-pills" role="group" aria-label="模型接口协议">
                      {selectedProtocols.map((item) => (
                        <button
                          key={item}
                          className={protocol === item ? 'active' : ''}
                          aria-pressed={protocol === item}
                          onClick={() => setProtocol(item)}
                        >
                          {protocolLabels[item]}
                        </button>
                      ))}
                    </div>
                    <label className="search-box luminous-float-box">
                      <Icon name="search" size={14} />
                      <input
                        aria-label="过滤模型"
                        value={modelSearch}
                        onChange={(e) => setModelSearch(e.target.value)}
                        placeholder="过滤模型"
                      />
                    </label>
                  </div>
                </div>
                <p className="model-check-hint">
                  选择接口协议后，点击模型行检测可用性并自动复制模型 ID。
                </p>
                <div className="api-model-list">
                  {shownModels.map((item) => {
                    const key = modelCheckKey(item.id)
                    const checked = checks[key]
                    const status = checkingKey === key ? 'pending' : checked?.status ?? 'idle'
                    const isCopied = copiedModelId === item.id
                    return (
                      <button
                        type="button"
                        className={`api-model-row ${status}${isCopied ? ' is-copied' : ''}`}
                        key={item.id}
                        title={
                          checked?.message
                            ? `${checked.message}（点击再次测试并复制 ID）`
                            : `测试可用性并复制 ${item.id} · ${protocolLabels[protocol]}`
                        }
                        onClick={() => void handleModelRowClick(item.id)}
                        disabled={!!checkingKey}
                      >
                        <span className={`model-dot ${status}`} />
                        <strong>{item.id}</strong>
                        {item.name && <small>{item.name}</small>}
                        <span className="api-model-tail">
                          {checked && (
                            <span className="model-latency tabular-nums">
                              {checked.latency_ms} ms
                            </span>
                          )}
                          <span className="api-model-copy" aria-hidden="true">
                            <Icon name={isCopied ? 'check' : 'copy'} size={12} />
                          </span>
                        </span>
                      </button>
                    )
                  })}
                  {!shownModels.length && (
                    <div className="empty">
                      <strong>
                        {models.length
                          ? '没有匹配的模型'
                          : result
                            ? '没有返回模型'
                            : selectedBusy
                              ? '正在读取模型列表…'
                              : selected.configured
                                ? '等待模型刷新'
                                : '尚未配置 API Key'}
                      </strong>
                      <span>
                        {models.length ? '调整过滤词试试。' : activeSet?.message ?? '点击刷新获取模型。'}
                      </span>
                    </div>
                  )}
                </div>
              </section>
            </>
          )}
        </main>
      </div>

      {editing !== undefined && (
        <ApiAccountModal
          original={editing}
          profiles={profiles}
          onClose={() => setEditing(undefined)}
          onSave={saveAccount}
          onDelete={editing ? () => remove(editing) : undefined}
          onRevealKey={revealApiKey}
        />
      )}
    </section>
  )
}
