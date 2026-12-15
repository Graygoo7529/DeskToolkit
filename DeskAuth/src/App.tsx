import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { AuroraButton, StageBackdropFx, StageCrest, TopBar } from '@desktoolkit/ui'
import { api } from './api'
import { accountSorts, compareAccounts, matchesAccount, type AccountSort } from './search'
import { readRecentMap, touchRecentAccount } from './recentStore'
import {
  isSessionUnlocked,
  lockPinSession,
  readPinConfig,
  touchPinActivity,
  type PinLockConfig,
} from './pinLock'
import type { Account, AppState, ContactLookup, TimeStatus } from './types'
import Icon from './components/Icon'
import AccountForm from './components/AccountForm'
import AccountDetail from './components/AccountDetail'
import AutocompleteInput from './components/AutocompleteInput'
import RelatedModal from './components/RelatedModal'
import StorageModal from './components/StorageModal'
import TotpModal from './components/TotpModal'
import TimeModal from './components/TimeModal'
import PinModal from './components/PinModal'
import PinLockScreen from './components/PinLockScreen'
import { timeLabel } from './clock'

export default function App() {
  const [state, setState] = useState<AppState | null>(null)
  const [loadError, setLoadError] = useState('')
  const [totpAccount, setTotpAccount] = useState<Account | null>(null)
  const [timeStatus, setTimeStatus] = useState<TimeStatus | null>(null)
  const [timeModal, setTimeModal] = useState(false)
  const acceptTime = useCallback(
    (next: TimeStatus) =>
      setTimeStatus((previous) =>
        previous && previous.revision > next.revision ? previous : next,
      ),
    [],
  )
  const [selected, setSelected] = useState('')
  const [query, setQuery] = useState('')
  const [platform, setPlatform] = useState('')
  const [group, setGroup] = useState('')
  const [searchOpen, setSearchOpen] = useState(false)
  const [order, setOrder] = useState<AccountSort>('recent')
  const [recentMap, setRecentMap] = useState<Record<string, number>>({})
  const [favorites, setFavorites] = useState(false)
  const [storage, setStorage] = useState(false)
  const [lookup, setLookup] = useState<ContactLookup | true | null>(null)
  const [form, setForm] = useState<Account | 'new' | null>(null)
  const [pinModal, setPinModal] = useState(false)
  const [pinConfig, setPinConfig] = useState<PinLockConfig>(() => readPinConfig())
  const [unlocked, setUnlocked] = useState<boolean>(() => isSessionUnlocked(readPinConfig()))
  const [copying, setCopying] = useState('')
  const [toast, setToast] = useState<{ message: string; error: boolean } | null>(null)

  const toastTimer = useRef<number>()
  const search = useRef<HTMLInputElement>(null)
  const platformInput = useRef<HTMLInputElement | null>(null)
  const searchToggle = useRef<HTMLButtonElement>(null)
  const currentIdRef = useRef('')

  const isLocked = pinConfig.enabled && !unlocked

  const notify = useCallback((message: string, error = false) => {
    setToast({ message, error })
    window.clearTimeout(toastTimer.current)
    toastTimer.current = window.setTimeout(() => setToast(null), error ? 6500 : 3000)
  }, [])

  const load = useCallback(() => {
    setLoadError('')
    api
      .state()
      .then((next) => {
        setState(next)
        setRecentMap(readRecentMap(next.dataDir))
      })
      .catch((e) => setLoadError(String(e)))
  }, [])

  useEffect(() => {
    load()
    return () => window.clearTimeout(toastTimer.current)
  }, [load])

  const lockNow = useCallback(() => {
    lockPinSession()
    setUnlocked(false)
    setForm(null)
    setStorage(false)
    setLookup(null)
    setTotpAccount(null)
    setTimeModal(false)
    setPinModal(false)
  }, [])

  // Idle timeout & activity tracking for frontend PIN lock
  useEffect(() => {
    if (!pinConfig.enabled) return
    const checkIdle = () => {
      const latest = readPinConfig()
      setPinConfig(latest)
      if (!isSessionUnlocked(latest)) {
        lockNow()
      }
    }
    checkIdle()
    const onActivity = () => {
      if (!isLocked) touchPinActivity()
    }
    const onVisibility = () => {
      if (!document.hidden) checkIdle()
    }
    window.addEventListener('pointerdown', onActivity, { passive: true })
    window.addEventListener('keydown', onActivity)
    window.addEventListener('focus', checkIdle)
    document.addEventListener('visibilitychange', onVisibility)
    const timer = window.setInterval(checkIdle, 5_000)
    return () => {
      window.removeEventListener('pointerdown', onActivity)
      window.removeEventListener('keydown', onActivity)
      window.removeEventListener('focus', checkIdle)
      document.removeEventListener('visibilitychange', onVisibility)
      window.clearInterval(timer)
    }
  }, [pinConfig.enabled, pinConfig.idleMinutes, isLocked, lockNow])

  useEffect(() => {
    let stopped = false
    let pending = false
    const refresh = async () => {
      if (pending) return
      pending = true
      try {
        const next = await api.timeStatus()
        if (!stopped) acceptTime(next)
      } catch {
        /* The dialog provides a manual retry if IPC is unavailable. */
      } finally {
        pending = false
      }
    }
    void refresh()
    const timer = window.setInterval(refresh, 1000)
    window.addEventListener('focus', refresh)
    return () => {
      stopped = true
      window.clearInterval(timer)
      window.removeEventListener('focus', refresh)
    }
  }, [acceptTime])

  const accounts = useMemo(
    () =>
      (state?.accounts ?? [])
        .filter(
          (a) =>
            (!favorites || a.favorite) &&
            (!group || a.group === group) &&
            matchesAccount(a, query, platform),
        )
        .sort((a, b) => compareAccounts(a, b, order, recentMap)),
    [state, favorites, group, query, platform, order, recentMap],
  )
  const current = accounts.find((a) => a.id === selected) ?? accounts[0]
  currentIdRef.current = current?.id ?? ''

  const accountsListRef = useRef<HTMLDivElement>(null)
  const rowTopsRef = useRef<Map<string, number>>(new Map())
  const prevOrderIdsRef = useRef<string[]>([])
  const pendingBubbleIdRef = useRef<string | null>(null)

  const recordRecent = useCallback(
    (accountId: string) => {
      if (!state?.dataDir) return
      pendingBubbleIdRef.current = accountId
      setSelected((prev) => prev || currentIdRef.current || accountId)
      setRecentMap(touchRecentAccount(state.dataDir, accountId))
    },
    [state?.dataDir],
  )

  // Lightweight FLIP "bubble-up" animation when recent-use or sort order moves a row in the sidebar
  useLayoutEffect(() => {
    const container = accountsListRef.current
    if (!container) return
    const nodes = Array.from(container.querySelectorAll<HTMLElement>('[data-account-id]'))
    const nextIds = nodes.map((el) => el.dataset.accountId || '')
    const prevIds = prevOrderIdsRef.current
    const bubbleId = pendingBubbleIdRef.current
    pendingBubbleIdRef.current = null

    const samePopulation =
      prevIds.length > 1 &&
      prevIds.length === nextIds.length &&
      prevIds.join(',') !== nextIds.join(',') &&
      nextIds.every((id) => rowTopsRef.current.has(id))

    const reducedMotion =
      typeof window !== 'undefined' &&
      window.matchMedia?.('(prefers-reduced-motion: reduce)').matches

    if (samePopulation && !reducedMotion) {
      for (const el of nodes) {
        const id = el.dataset.accountId || ''
        const prevTop = rowTopsRef.current.get(id)
        const nextTop = el.getBoundingClientRect().top
        if (prevTop === undefined) continue
        const deltaY = prevTop - nextTop
        if (Math.abs(deltaY) < 1.5 || typeof el.animate !== 'function') continue
        if (id === bubbleId || deltaY > 2) {
          el.classList.add('is-bubbling')
          const anim = el.animate(
            [
              { transform: `translate3d(0, ${deltaY}px, 0) scale(0.988)` },
              { transform: 'translate3d(0, -2px, 0) scale(1.012)', offset: 0.74 },
              { transform: 'translate3d(0, 0, 0) scale(1)' },
            ],
            { duration: 310, easing: 'cubic-bezier(0.22, 1, 0.36, 1)' },
          )
          const clear = () => el.classList.remove('is-bubbling')
          anim.onfinish = clear
          anim.oncancel = clear
        } else {
          el.animate(
            [
              { transform: `translate3d(0, ${deltaY}px, 0)` },
              { transform: 'translate3d(0, 0, 0)' },
            ],
            { duration: 270, easing: 'cubic-bezier(0.22, 1, 0.36, 1)' },
          )
        }
      }
    }

    const fresh = new Map<string, number>()
    for (const el of nodes) {
      const id = el.dataset.accountId
      if (id) fresh.set(id, el.getBoundingClientRect().top)
    }
    rowTopsRef.current = fresh
    prevOrderIdsRef.current = nextIds
  }, [accounts])

  useEffect(() => {
    const key = (e: KeyboardEvent) => {
      if (
        isLocked ||
        form ||
        storage ||
        lookup ||
        totpAccount ||
        timeModal ||
        pinModal
      ) {
        return
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'k') {
        e.preventDefault()
        setSearchOpen(true)
        search.current?.focus()
        return
      }
      if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'p') {
        e.preventDefault()
        platformInput.current?.focus()
        platformInput.current?.select()
        return
      }
      const activeEl = document.activeElement as HTMLElement | null
      const tag = activeEl?.tagName
      const inEditable =
        tag === 'INPUT' ||
        tag === 'TEXTAREA' ||
        tag === 'SELECT' ||
        Boolean(activeEl?.isContentEditable)

      if (!inEditable) {
        if (e.key === '/' && !e.ctrlKey && !e.metaKey && !e.altKey) {
          e.preventDefault()
          platformInput.current?.focus()
          platformInput.current?.select()
          return
        }
        // Pure-keyboard account switching (ArrowUp / ArrowDown)
        if ((e.key === 'ArrowDown' || e.key === 'ArrowUp') && !e.ctrlKey && !e.metaKey && !e.altKey && accounts.length > 1) {
          e.preventDefault()
          const idx = accounts.findIndex((a) => a.id === current?.id)
          const base = idx >= 0 ? idx : 0
          const delta = e.key === 'ArrowDown' ? 1 : -1
          const next = accounts[(base + delta + accounts.length) % accounts.length]
          if (next) setSelected(next.id)
          return
        }
        // Ctrl+Shift+C -> copy password; Ctrl+C (when no text is selected) -> copy 2FA code (or password fallback)
        if ((e.ctrlKey || e.metaKey) && e.key.toLowerCase() === 'c' && current) {
          const hasTextSelection = Boolean(window.getSelection()?.toString().trim())
          if (e.shiftKey) {
            if (current.hasPassword) {
              e.preventDefault()
              void api
                .copyPassword(current.id)
                .then(() => {
                  recordRecent(current.id)
                  notify('密码已复制')
                })
                .catch((err) => notify(String(err), true))
            }
            return
          }
          if (!hasTextSelection) {
            if (current.totp) {
              e.preventDefault()
              void api
                .code(current.id)
                .then((otp) => api.copy(otp.code))
                .then(() => {
                  recordRecent(current.id)
                  notify('验证码已复制')
                })
                .catch((err) => notify(String(err), true))
              return
            }
            if (current.hasPassword) {
              e.preventDefault()
              void api
                .copyPassword(current.id)
                .then(() => {
                  recordRecent(current.id)
                  notify('密码已复制')
                })
                .catch((err) => notify(String(err), true))
            }
          }
        }
      }
    }
    window.addEventListener('keydown', key)
    return () => window.removeEventListener('keydown', key)
  }, [
    isLocked,
    form,
    storage,
    lookup,
    totpAccount,
    timeModal,
    pinModal,
    accounts,
    current,
    recordRecent,
    notify,
  ])

  useEffect(() => {
    if (searchOpen && !isLocked) search.current?.focus()
  }, [searchOpen, isLocked])

  const closeSearch = () => {
    setQuery('')
    setSearchOpen(false)
    searchToggle.current?.focus()
  }

  const groups = useMemo(
    () => [...new Set(state?.accounts.map((a) => a.group).filter(Boolean) ?? [])].sort(),
    [state],
  )
  const platforms = useMemo(
    () => [...new Set(state?.accounts.map((a) => a.platform) ?? [])].sort(),
    [state],
  )

  const clearFilters = () => {
    setQuery('')
    setPlatform('')
    setGroup('')
    setFavorites(false)
  }

  const changeState = (next: AppState) => {
    if (next.dataDir !== state?.dataDir) {
      setSelected('')
      clearFilters()
      setLookup(null)
      setForm(null)
      setTotpAccount(null)
      setRecentMap(readRecentMap(next.dataDir))
    } else if (group && !next.accounts.some((a) => a.group === group)) {
      setGroup('')
    }
    setState(next)
  }

  async function quickCopy(a: Account) {
    if (copying) return
    setCopying(a.id)
    try {
      await api.copyPassword(a.id)
      recordRecent(a.id)
      notify(`${a.platform} 的密码已复制`)
    } catch (e) {
      notify(String(e), true)
    } finally {
      setCopying('')
    }
  }

  return (
    <div className="deskauth-stage luminous-stage lm-stage-enter">
      <StageBackdropFx />
      <TopBar
        title="DeskAuth"
        icon={<img className="logo" src="/app-icon.svg" alt="" />}
        badge={<span className="version">0.4</span>}
        actions={
          isLocked ? undefined : (
            <>
              <button
                className={`time-button ${timeStatus?.error ? 'warning' : ''}`}
                aria-label="时间校准"
                onClick={() => setTimeModal(true)}
              >
                <Icon name="clock" size={14} />
                <span>{timeLabel(timeStatus)}</span>
              </button>
              {pinConfig.enabled && (
                <button
                  className="icon-btn"
                  aria-label="立即锁定"
                  title="立即锁定界面"
                  onClick={lockNow}
                >
                  <Icon name="lock" size={14} />
                </button>
              )}
              <button
                className={`btn ${pinConfig.enabled ? 'pin-active' : ''}`}
                aria-label="界面锁"
                onClick={() => setPinModal(true)}
              >
                <Icon name={pinConfig.enabled ? 'lock' : 'unlock'} size={14} />
                界面锁
              </button>
              <button className="btn" disabled={!state?.dataDir} onClick={() => setLookup(true)}>
                <Icon name="link" size={14} />
                关联查询
              </button>
              <button className="btn data-button" disabled={!state} onClick={() => setStorage(true)}>
                <Icon name="folder" size={15} />
                数据管理
              </button>
            </>
          )
        }
      />
      <StageCrest active={!!timeStatus?.syncing} />

      {isLocked ? (
        <PinLockScreen
          config={pinConfig}
          onConfigChange={setPinConfig}
          onUnlocked={(next) => {
            setPinConfig(next)
            setUnlocked(true)
          }}
        />
      ) : (
        <div className="app">
          {!state ? (
            <main className="welcome glass-panel">
              <div className="welcome-icon">
                <Icon name="book" size={36} />
              </div>
              <h2>{loadError ? '暂时无法读取账户' : '正在加载 DeskAuth…'}</h2>
              {loadError && (
                <>
                  <p className="form-error" role="alert">
                    {loadError}
                  </p>
                  <button className="btn" onClick={load}>
                    重试
                  </button>
                </>
              )}
            </main>
          ) : !state.dataDir ? (
            <main className="welcome glass-panel">
              <img className="welcome-logo" src="/app-icon.svg" alt="" />
              <h2>DeskAuth</h2>
              {state.startupError && (
                <p className="form-error" role="alert">
                  {state.startupError}
                </p>
              )}
              <AuroraButton className="btn primary" onClick={() => setStorage(true)}>
                <Icon name="folder" size={16} />
                选择数据目录
                <Icon name="arrow" size={16} />
              </AuroraButton>
            </main>
          ) : (
            <main className="workspace">
              <aside className="accounts-pane chrome-sidebar" aria-label="平台账户列表">
                <div className="pane-head">
                  <h2>
                    平台账户<span className="count tabular-nums">{state.accounts.length}</span>
                  </h2>
                  <div className="pane-actions">
                    <button
                      ref={searchToggle}
                      className={`icon-btn ${searchOpen ? 'is-active' : ''}`}
                      aria-label={searchOpen ? '收起账户搜索' : '展开账户搜索'}
                      aria-expanded={searchOpen}
                      aria-controls="account-search"
                      title="搜索账户 · Ctrl+K"
                      onClick={() => (searchOpen ? closeSearch() : setSearchOpen(true))}
                    >
                      <Icon name="search" size={16} />
                    </button>
                    <label
                      className="sort-control"
                      title={`排序：${accountSorts.find((item) => item.value === order)?.label}`}
                    >
                      <Icon name="sort" size={16} />
                      <select
                        aria-label="账户排序"
                        value={order}
                        onChange={(e) => {
                          if (current) setSelected(current.id)
                          setOrder(e.target.value as AccountSort)
                        }}
                      >
                        {accountSorts.map((item) => (
                          <option key={item.value} value={item.value}>
                            {item.label}
                          </option>
                        ))}
                      </select>
                    </label>
                    <button
                      className="icon-btn add-button aurora-sheath-hover"
                      aria-label="添加账户"
                      title="添加账户"
                      onClick={() => setForm('new')}
                    >
                      <Icon name="plus" size={18} />
                    </button>
                  </div>
                </div>
                <div className="list-tools">
                  {searchOpen && (
                    <div id="account-search" className="search-box account-search luminous-float-box">
                      <Icon name="search" size={15} />
                      <input
                        ref={search}
                        aria-label="搜索账户"
                        value={query}
                        onChange={(e) => setQuery(e.target.value)}
                        onKeyDown={(e) => {
                          if (e.key === 'Escape') {
                            e.preventDefault()
                            closeSearch()
                          }
                        }}
                        placeholder="用户名、手机号、邮箱…"
                      />
                      {query ? (
                        <button
                          className="icon-btn"
                          aria-label="清除账户搜索"
                          onClick={() => {
                            setQuery('')
                            search.current?.focus()
                          }}
                        >
                          <Icon name="close" size={12} />
                        </button>
                      ) : (
                        <kbd>Esc</kbd>
                      )}
                    </div>
                  )}
                  <div className="search-box platform-search luminous-float-box">
                    <Icon name="grid" size={15} />
                    <AutocompleteInput
                      inputRef={platformInput}
                      ariaLabel="检索平台"
                      options={platforms}
                      value={platform}
                      onChange={setPlatform}
                      placeholder="检索平台"
                    />
                    {platform ? (
                      <button
                        className="icon-btn"
                        aria-label="清除平台检索"
                        onClick={() => setPlatform('')}
                      >
                        <Icon name="close" size={12} />
                      </button>
                    ) : (
                      <kbd title="按 Ctrl+P 或 / 快速定位平台检索">Ctrl+P</kbd>
                    )}
                  </div>
                  <div className="filter-row">
                    <div className="segmented">
                      <button
                        aria-pressed={!favorites}
                        className={!favorites ? 'active' : ''}
                        onClick={() => setFavorites(false)}
                      >
                        全部
                      </button>
                      <button
                        aria-pressed={favorites}
                        className={favorites ? 'active' : ''}
                        onClick={() => setFavorites(true)}
                      >
                        <Icon name="star" size={12} />
                        收藏
                      </button>
                    </div>
                    <select
                      className="group-select"
                      aria-label="筛选分组"
                      value={group}
                      onChange={(e) => setGroup(e.target.value)}
                    >
                      <option value="">全部分组</option>
                      {groups.map((g) => (
                        <option key={g} value={g}>
                          {g}
                        </option>
                      ))}
                    </select>
                  </div>
                  {(query || platform || group || favorites) && (
                    <div className="filter-summary tabular-nums">
                      <span>
                        {accounts.length} / {state.accounts.length} 个账户
                      </span>
                      <button className="text-btn" onClick={clearFilters}>
                        重置筛选
                      </button>
                    </div>
                  )}
                </div>
                <div ref={accountsListRef} className="accounts-list">
                  {accounts.length ? (
                    accounts.map((a) => (
                      <div
                        key={a.id}
                        data-account-id={a.id}
                        className={`account-row aurora-sheath-hover ${a.id === current?.id ? 'active aurora-sheath-calm' : ''}`}
                        style={{ '--account-color': a.color } as CSSProperties}
                      >
                        <button
                          className="account-select"
                          aria-pressed={a.id === current?.id}
                          aria-label={`选择 ${a.platform} ${a.username} ${a.alias}`}
                          onClick={() => setSelected(a.id)}
                        >
                          <div className="avatar">{a.platform.slice(0, 2)}</div>
                          <div className="account-copy">
                            <strong>
                              {a.platform}
                              {a.favorite && <Icon name="star" size={11} />}
                            </strong>
                            <small>
                              {a.alias ? `${a.alias} · ` : ''}
                              {a.username}
                            </small>
                            <span className="account-row-meta tabular-nums">
                              {a.group || '未分组'}
                              <span>
                                {a.phones.length > 0 && (
                                  <>
                                    <Icon name="phone" size={10} />
                                    {a.phones.length}
                                  </>
                                )}
                                {a.emails.length > 0 && (
                                  <>
                                    <Icon name="mail" size={10} />
                                    {a.emails.length}
                                  </>
                                )}
                              </span>
                            </span>
                          </div>
                        </button>
                        <button
                          className="icon-btn quick-copy"
                          disabled={!a.hasPassword || !!copying}
                          aria-label={`快速复制密码 ${a.platform} ${a.username} ${a.alias}`}
                          title={a.hasPassword ? '快速复制密码' : '尚未记录密码'}
                          onClick={() => void quickCopy(a)}
                        >
                          <Icon name={copying === a.id ? 'clock' : 'copy'} size={14} />
                        </button>
                      </div>
                    ))
                  ) : (
                    <div className="list-empty">
                      <Icon name="search" size={25} />
                      <p>{state.accounts.length ? '没有匹配的账户' : '还没有平台账户'}</p>
                      {state.accounts.length ? (
                        <button className="text-btn" onClick={clearFilters}>
                          清除筛选
                        </button>
                      ) : (
                        <button className="text-btn" onClick={() => setForm('new')}>
                          添加第一个账户
                        </button>
                      )}
                    </div>
                  )}
                </div>
              </aside>

              {current ? (
                <AccountDetail
                  key={`${state.dataDir}:${current.id}:${current.updatedAt}`}
                  account={current}
                  timeStatus={timeStatus}
                  onTimeStatus={acceptTime}
                  onConfigureTotp={() => setTotpAccount(current)}
                  onRecordRecent={recordRecent}
                  onChange={changeState}
                  onEdit={() => setForm(current)}
                  onLookup={setLookup}
                  notify={notify}
                />
              ) : (
                <section className="detail-pane empty-detail">
                  <div className="welcome-icon">
                    <Icon name="book" size={36} />
                  </div>
                  <h2>{state.accounts.length ? '暂无可显示的账户' : '添加你的第一个账户'}</h2>
                  {!state.accounts.length && (
                    <AuroraButton className="btn primary" onClick={() => setForm('new')}>
                      <Icon name="plus" size={16} />
                      添加账户
                    </AuroraButton>
                  )}
                </section>
              )}
            </main>
          )}
        </div>
      )}

      {!isLocked && form && state && (
        <AccountForm
          account={form === 'new' ? undefined : form}
          groups={groups}
          platforms={platforms}
          onClose={() => setForm(null)}
          onSave={(next, id) => {
            changeState(next)
            setSelected(id)
            clearFilters()
            setForm(null)
            notify('账户已保存')
          }}
        />
      )}
      {!isLocked && lookup && state && (
        <RelatedModal
          accounts={state.accounts}
          initial={lookup === true ? undefined : lookup}
          onClose={() => setLookup(null)}
          onSelect={(id) => {
            setSelected(id)
            clearFilters()
            setLookup(null)
          }}
        />
      )}
      {!isLocked && storage && state && (
        <StorageModal
          state={state}
          onChange={changeState}
          onClose={() => setStorage(false)}
          notify={notify}
        />
      )}
      {!isLocked && totpAccount && (
        <TotpModal
          account={totpAccount}
          onClose={() => setTotpAccount(null)}
          onSave={(next) => {
            changeState(next)
            setTotpAccount(null)
          }}
        />
      )}
      {!isLocked && timeModal && (
        <TimeModal status={timeStatus} onChange={acceptTime} onClose={() => setTimeModal(false)} />
      )}
      {!isLocked && pinModal && (
        <PinModal
          config={pinConfig}
          onChange={(next) => {
            setPinConfig(next)
            setUnlocked(isSessionUnlocked(next))
          }}
          onLockNow={lockNow}
          onClose={() => setPinModal(false)}
          notify={notify}
        />
      )}
      {toast && (
        <div role={toast.error ? 'alert' : 'status'} className={`toast ${toast.error ? 'error' : ''}`}>
          <Icon name={toast.error ? 'info' : 'check'} size={16} />
          {toast.message}
        </div>
      )}
    </div>
  )
}
