import { useEffect, useRef, useState, type FormEvent } from 'react'
import { AuroraButton } from '@desktoolkit/ui'
import Icon from './Icon'
import { ModalShell } from './Modals'
import {
  configureStartupPassword,
  disableStartupPassword,
  IDLE_OPTIONS,
  isStartupPasswordQuickMatch,
  markStartupSessionUnlocked,
  verifyStartupPassword,
  writeStartupLockConfig,
  type StartupLockConfig,
} from '../startupLock'

export function StartupLockScreen({
  config,
  onConfigChange,
  onUnlocked,
}: {
  config: StartupLockConfig
  onConfigChange: (next: StartupLockConfig) => void
  onUnlocked: (next: StartupLockConfig) => void
}) {
  const [password, setPassword] = useState('')
  const [visible, setVisible] = useState(false)
  const [error, setError] = useState('')
  const [shaking, setShaking] = useState(false)
  const [verifying, setVerifying] = useState(false)
  const [unlocking, setUnlocking] = useState(false)
  const [now, setNow] = useState(() => Date.now())
  const latestPasswordRef = useRef('')
  latestPasswordRef.current = password

  const remainSec = Math.max(0, Math.ceil((config.lockedUntil - now) / 1000))
  const temporarilyLocked = remainSec > 0

  useEffect(() => {
    if (!temporarilyLocked) return
    const timer = window.setInterval(() => setNow(Date.now()), 250)
    return () => window.clearInterval(timer)
  }, [temporarilyLocked])

  const formatCountdown = (sec: number) => {
    if (sec < 60) return `${sec} 秒`
    const m = Math.floor(sec / 60)
    const s = sec % 60
    return `${m}:${String(s).padStart(2, '0')}`
  }

  const completeUnlock = (unlockedConfig: StartupLockConfig) => {
    setUnlocking(true)
    setError('')
    onConfigChange(unlockedConfig)
    window.setTimeout(() => {
      setPassword('')
      onUnlocked(unlockedConfig)
    }, 85)
  }

  async function handleInputChange(nextVal: string) {
    latestPasswordRef.current = nextVal
    setPassword(nextVal)
    setError('')
    if (temporarilyLocked || verifying || unlocking || nextVal.length < 4) return
    const matched = await isStartupPasswordQuickMatch(config, nextVal)
    if (matched && latestPasswordRef.current === nextVal && !unlocking) {
      const unlocked = markStartupSessionUnlocked(config, Date.now())
      completeUnlock(unlocked)
    }
  }

  async function submit(e: FormEvent) {
    e.preventDefault()
    if (verifying || unlocking || temporarilyLocked || !password) return
    setVerifying(true)
    try {
      const res = await verifyStartupPassword(config, password, Date.now())
      setNow(Date.now())
      if (res.ok) {
        completeUnlock(res.config)
      } else {
        onConfigChange(res.config)
        setPassword('')
        setError(res.error ?? '密码不正确')
        setShaking(true)
        window.setTimeout(() => setShaking(false), 420)
      }
    } finally {
      setVerifying(false)
    }
  }

  return (
    <main className="startup-lock-stage" aria-label="启动密码验证界面">
      <div className="lm-lock-stage-wrap">
        <div className="lm-lock-nebula-halo" aria-hidden="true" />

        <section
          className={`startup-lock-card lm-vault-lock-card${unlocking ? ' is-unlocking' : ''}`}
        >
          <div
            className={`lm-orbital-crest${temporarilyLocked ? ' is-locked' : ''}${unlocking ? ' is-unlocked' : ''}`}
          >
            <span className="lm-orbital-ring is-outer" aria-hidden="true">
              <i className="lm-orbital-star is-a" />
              <i className="lm-orbital-star is-b" />
            </span>
            <span className="lm-orbital-ring is-inner" aria-hidden="true" />
            <div className="lm-orbital-core">
              <Icon name={unlocking ? 'unlock' : 'lock'} size={21} />
            </div>
          </div>

          <span className="startup-lock-eyebrow">NEBULA VAULT GUARD</span>
          <h2>{temporarilyLocked ? '界面已暂时锁定' : 'DeskAPI 已受密码保护'}</h2>
          <p className="startup-lock-sub tabular-nums">
            {temporarilyLocked
              ? `连续输入错误，请等待 ${formatCountdown(remainSec)} 后再试`
              : '输入启动密码即刻自动解锁 Provider、额度探测与密钥备忘'}
          </p>

          <form onSubmit={(e) => void submit(e)} className="startup-lock-form">
            <div className={`startup-lock-field${shaking ? ' is-shaking' : ''}`}>
              <input
                autoFocus
                aria-label="启动密码"
                type={visible ? 'text' : 'password'}
                value={password}
                disabled={temporarilyLocked || verifying || unlocking}
                onChange={(e) => void handleInputChange(e.target.value)}
                placeholder="输入启动密码，输对即自动解锁"
              />
              <button
                type="button"
                className="icon-btn"
                aria-label={visible ? '隐藏启动密码' : '显示启动密码'}
                disabled={temporarilyLocked || unlocking}
                onClick={() => setVisible((v) => !v)}
              >
                <Icon name={visible ? 'hide' : 'eye'} size={15} />
              </button>
            </div>

            <div className="startup-lock-feedback" aria-live="polite">
              {temporarilyLocked ? (
                <span className="startup-lockout-pill tabular-nums" role="alert">
                  冷却倒计时 · {formatCountdown(remainSec)}
                </span>
              ) : error ? (
                <span className="startup-error-text" role="alert">
                  {error}
                </span>
              ) : null}
            </div>

            <AuroraButton
              type="submit"
              className="btn btn-primary startup-unlock-btn"
              disabled={temporarilyLocked || verifying || unlocking || !password}
            >
              <Icon name="unlock" size={14} />
              解锁进入 DeskAPI
            </AuroraButton>
          </form>
        </section>
      </div>
    </main>
  )
}

export function StartupLockModal({
  config,
  onClose,
  onSaved,
  onLockNow,
  onNotify,
}: {
  config: StartupLockConfig
  onClose: () => void
  onSaved: (next: StartupLockConfig) => void
  onLockNow: () => void
  onNotify: (kind: 'success' | 'error', text: string) => void
}) {
  const [mode, setMode] = useState<'manage' | 'setup' | 'disable'>(
    config.enabled ? 'manage' : 'setup',
  )
  const [currentPwd, setCurrentPwd] = useState('')
  const [nextPwd, setNextPwd] = useState('')
  const [confirmPwd, setConfirmPwd] = useState('')
  const [idleMinutes, setIdleMinutes] = useState(config.idleMinutes)
  const [error, setError] = useState('')
  const [busy, setBusy] = useState(false)

  async function handleSetup(e: FormEvent) {
    e.preventDefault()
    if (busy) return
    setError('')
    if (nextPwd.length < 4 || nextPwd.length > 64) {
      setError('启动密码长度需为 4 至 64 个字符')
      return
    }
    if (nextPwd !== confirmPwd) {
      setError('两次输入的启动密码不一致')
      return
    }
    setBusy(true)
    try {
      if (config.enabled) {
        const check = await verifyStartupPassword(config, currentPwd)
        if (!check.ok) {
          onSaved(check.config)
          setError(check.error ?? '当前启动密码不正确')
          return
        }
      }
      const saved = await configureStartupPassword(nextPwd, idleMinutes)
      onSaved(saved)
      onNotify('success', config.enabled ? '启动密码已更新' : '已启用启动密码保护')
      onClose()
    } catch (err) {
      setError(String(err))
    } finally {
      setBusy(false)
    }
  }

  async function handleDisable(e: FormEvent) {
    e.preventDefault()
    if (busy) return
    setError('')
    setBusy(true)
    try {
      const check = await verifyStartupPassword(config, currentPwd)
      if (!check.ok) {
        onSaved(check.config)
        setError(check.error ?? '当前启动密码不正确')
        return
      }
      const next = disableStartupPassword()
      onSaved(next)
      onNotify('success', '启动密码已关闭')
      onClose()
    } finally {
      setBusy(false)
    }
  }

  function handleIdleChange(minutes: number) {
    setIdleMinutes(minutes)
    if (config.enabled && mode === 'manage') {
      const next = writeStartupLockConfig({ ...config, idleMinutes: minutes })
      onSaved(next)
      onNotify('success', '锁定策略已更新')
    }
  }

  return (
    <ModalShell title="启动密码保护" onClose={onClose}>
      {mode === 'manage' && config.enabled && (
        <div>
          <label className="field">
            <span>自动重新验证时机</span>
            <select
              aria-label="自动重新验证时机"
              value={idleMinutes}
              onChange={(e) => handleIdleChange(Number(e.target.value))}
            >
              {IDLE_OPTIONS.map((opt) => (
                <option key={opt.value} value={opt.value}>
                  {opt.label}
                </option>
              ))}
            </select>
          </label>
          <p className="field-hint">
            开启后每次启动 DeskAPI 时均需输入密码方可查看或探测密钥；连续 5 次输错将暂时锁定界面。
          </p>
          <div className="startup-manage-actions">
            <AuroraButton
              type="button"
              className="btn btn-primary"
              onClick={() => {
                onClose()
                onLockNow()
              }}
            >
              <Icon name="lock" size={14} />
              立即锁定
            </AuroraButton>
            <button
              type="button"
              className="btn btn-ghost"
              onClick={() => {
                setError('')
                setCurrentPwd('')
                setNextPwd('')
                setConfirmPwd('')
                setMode('setup')
              }}
            >
              修改密码
            </button>
            <button
              type="button"
              className="text-btn danger"
              onClick={() => {
                setError('')
                setCurrentPwd('')
                setMode('disable')
              }}
            >
              关闭启动密码
            </button>
          </div>
        </div>
      )}

      {mode === 'setup' && (
        <form onSubmit={(e) => void handleSetup(e)} autoComplete="off">
          <fieldset disabled={busy}>
            {config.enabled && (
              <label className="field">
                <span>当前启动密码</span>
                <input
                  autoFocus
                  type="password"
                  required
                  value={currentPwd}
                  onChange={(e) => setCurrentPwd(e.target.value)}
                  placeholder="输入当前启动密码"
                />
              </label>
            )}
            <div className="field-grid">
              <label className="field">
                <span>新启动密码</span>
                <input
                  autoFocus={!config.enabled}
                  aria-label="新启动密码"
                  type="password"
                  required
                  minLength={4}
                  maxLength={64}
                  value={nextPwd}
                  onChange={(e) => setNextPwd(e.target.value)}
                  placeholder="4–64 位数字或字符"
                />
              </label>
              <label className="field">
                <span>确认新密码</span>
                <input
                  aria-label="确认新密码"
                  type="password"
                  required
                  minLength={4}
                  maxLength={64}
                  value={confirmPwd}
                  onChange={(e) => setConfirmPwd(e.target.value)}
                  placeholder="再次输入密码"
                />
              </label>
            </div>
            <label className="field">
              <span>自动重新验证时机</span>
              <select
                aria-label="自动重新验证时机"
                value={idleMinutes}
                onChange={(e) => setIdleMinutes(Number(e.target.value))}
              >
                {IDLE_OPTIONS.map((opt) => (
                  <option key={opt.value} value={opt.value}>
                    {opt.label}
                  </option>
                ))}
              </select>
            </label>
            {error && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
            <div className="modal-actions">
              <button
                type="button"
                className="btn btn-ghost"
                onClick={() => (config.enabled ? setMode('manage') : onClose())}
              >
                取消
              </button>
              <AuroraButton type="submit" className="btn btn-primary">
                {config.enabled ? '保存新密码' : '启用启动密码'}
              </AuroraButton>
            </div>
          </fieldset>
        </form>
      )}

      {mode === 'disable' && (
        <form onSubmit={(e) => void handleDisable(e)} autoComplete="off">
          <fieldset disabled={busy}>
            <label className="field">
              <span>输入当前启动密码以确认关闭</span>
              <input
                autoFocus
                type="password"
                required
                value={currentPwd}
                onChange={(e) => setCurrentPwd(e.target.value)}
                placeholder="当前启动密码"
              />
            </label>
            {error && (
              <p className="form-error" role="alert">
                {error}
              </p>
            )}
            <div className="modal-actions">
              <button type="button" className="btn btn-ghost" onClick={() => setMode('manage')}>
                返回
              </button>
              <button type="submit" className="btn btn-danger-solid">
                确认关闭启动密码
              </button>
            </div>
          </fieldset>
        </form>
      )}
    </ModalShell>
  )
}
