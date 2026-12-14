import { useCallback, useEffect, useState } from 'react'
import Icon from './Icon'
import { verifyPinAttempt, type PinLockConfig } from '../pinLock'

export default function PinLockScreen({
  config,
  onConfigChange,
  onUnlocked,
}: {
  config: PinLockConfig
  onConfigChange: (next: PinLockConfig) => void
  onUnlocked: (next: PinLockConfig) => void
}) {
  const [digits, setDigits] = useState('')
  const [error, setError] = useState('')
  const [shaking, setShaking] = useState(false)
  const [verifying, setVerifying] = useState(false)
  const [now, setNow] = useState(() => Date.now())

  const lockedRemainSec = Math.max(0, Math.ceil((config.lockedUntil - now) / 1000))
  const isTemporarilyLocked = lockedRemainSec > 0

  useEffect(() => {
    if (!isTemporarilyLocked) return
    const timer = window.setInterval(() => setNow(Date.now()), 250)
    return () => window.clearInterval(timer)
  }, [isTemporarilyLocked])

  const submitPin = useCallback(
    async (candidate: string) => {
      if (verifying) return
      setVerifying(true)
      try {
        const res = await verifyPinAttempt(config, candidate, Date.now())
        setNow(Date.now())
        onConfigChange(res.config)
        if (res.ok) {
          setDigits('')
          setError('')
          onUnlocked(res.config)
        } else {
          setDigits('')
          setError(res.error ?? 'PIN 不正确')
          setShaking(true)
          window.setTimeout(() => setShaking(false), 420)
        }
      } finally {
        setVerifying(false)
      }
    },
    [config, onConfigChange, onUnlocked, verifying],
  )

  const appendDigit = useCallback(
    (d: string) => {
      if (isTemporarilyLocked || verifying) return
      setError('')
      setDigits((prev) => {
        if (prev.length >= config.pinLength) return prev
        const next = prev + d
        if (next.length === config.pinLength) {
          void submitPin(next)
        }
        return next
      })
    },
    [config.pinLength, isTemporarilyLocked, submitPin, verifying],
  )

  const backspace = useCallback(() => {
    if (isTemporarilyLocked || verifying) return
    setDigits((prev) => prev.slice(0, -1))
  }, [isTemporarilyLocked, verifying])

  const clearDigits = useCallback(() => {
    if (isTemporarilyLocked || verifying) return
    setDigits('')
    setError('')
  }, [isTemporarilyLocked, verifying])

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.ctrlKey || event.metaKey || event.altKey) return
      if (/^\d$/.test(event.key)) {
        event.preventDefault()
        appendDigit(event.key)
      } else if (event.key === 'Backspace') {
        event.preventDefault()
        backspace()
      } else if (event.key === 'Escape') {
        event.preventDefault()
        clearDigits()
      }
    }
    window.addEventListener('keydown', onKeyDown)
    return () => window.removeEventListener('keydown', onKeyDown)
  }, [appendDigit, backspace, clearDigits])

  const formatCountdown = (sec: number) => {
    if (sec < 60) return `${sec} 秒`
    const m = Math.floor(sec / 60)
    const s = sec % 60
    return `${m}:${String(s).padStart(2, '0')}`
  }

  return (
    <main className="pin-lock-stage" aria-label="PIN 解锁界面">
      <section className="pin-lock-card glass-elev luminous-float-box aurora-sheath-calm">
        <div className={`pin-lock-emblem${isTemporarilyLocked ? ' is-locked' : ''}`}>
          <Icon name="lock" size={22} />
        </div>
        <h2>{isTemporarilyLocked ? '界面已暂时锁定' : 'DeskAuth 已锁定'}</h2>
        <p className="pin-lock-sub tabular-nums">
          {isTemporarilyLocked
            ? `连续输入错误，请等待 ${formatCountdown(lockedRemainSec)} 后再试`
            : `请输入 ${config.pinLength} 位数字 PIN 解锁本地账户与 2FA 视图`}
        </p>

        <div
          className={`pin-dots${shaking ? ' is-shaking' : ''}${isTemporarilyLocked ? ' is-disabled' : ''}`}
          role="status"
          aria-label={`已输入 ${digits.length} / ${config.pinLength} 位 PIN`}
          data-testid="pin-dots"
        >
          {Array.from({ length: config.pinLength }, (_, idx) => (
            <span
              key={idx}
              className={`pin-dot${idx < digits.length ? ' is-filled' : ''}`}
            />
          ))}
        </div>

        <div className="pin-feedback" aria-live="polite">
          {isTemporarilyLocked ? (
            <span className="pin-lockout-pill tabular-nums" role="alert">
              冷却倒计时 · {formatCountdown(lockedRemainSec)}
            </span>
          ) : error ? (
            <span className="pin-error-text" role="alert">
              {error}
            </span>
          ) : (
            <span className="pin-hint-text">支持键盘数字键直接输入 · 本地前端保护</span>
          )}
        </div>

        <div className="pin-keypad" role="group" aria-label="PIN 数字键盘">
          {['1', '2', '3', '4', '5', '6', '7', '8', '9'].map((digit) => (
            <button
              key={digit}
              type="button"
              className="pin-key aurora-sheath-hover tabular-nums"
              disabled={isTemporarilyLocked || verifying}
              onClick={() => appendDigit(digit)}
            >
              {digit}
            </button>
          ))}
          <button
            type="button"
            className="pin-key pin-key-aux"
            disabled={isTemporarilyLocked || verifying || digits.length === 0}
            aria-label="清空 PIN"
            onClick={clearDigits}
          >
            清空
          </button>
          <button
            type="button"
            className="pin-key aurora-sheath-hover tabular-nums"
            disabled={isTemporarilyLocked || verifying}
            onClick={() => appendDigit('0')}
          >
            0
          </button>
          <button
            type="button"
            className="pin-key pin-key-aux"
            disabled={isTemporarilyLocked || verifying || digits.length === 0}
            aria-label="退格"
            onClick={backspace}
          >
            <Icon name="backspace" size={16} />
          </button>
        </div>
      </section>
    </main>
  )
}
