import { useCallback, useEffect, useRef, useState } from 'react'
import Icon from './Icon'
import {
  isPinQuickMatch,
  markPinSessionUnlocked,
  verifyPinAttempt,
  type PinLockConfig,
} from '../pinLock'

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
  const [unlocking, setUnlocking] = useState(false)
  const [now, setNow] = useState(() => Date.now())
  const imeShieldRef = useRef<HTMLInputElement>(null)
  const digitsRef = useRef('')
  digitsRef.current = digits

  const lockedRemainSec = Math.max(0, Math.ceil((config.lockedUntil - now) / 1000))
  const isTemporarilyLocked = lockedRemainSec > 0

  // Keep hidden password input focused so Windows Chinese IME automatically stays in direct ASCII/digit mode
  const focusImeShield = useCallback(() => {
    if (!isTemporarilyLocked) {
      imeShieldRef.current?.focus({ preventScroll: true })
    }
  }, [isTemporarilyLocked])

  useEffect(() => {
    focusImeShield()
  }, [focusImeShield])

  useEffect(() => {
    if (!isTemporarilyLocked) return
    const timer = window.setInterval(() => setNow(Date.now()), 250)
    return () => window.clearInterval(timer)
  }, [isTemporarilyLocked])

  const completeUnlock = useCallback(
    (unlockedConfig: PinLockConfig) => {
      setUnlocking(true)
      setError('')
      onConfigChange(unlockedConfig)
      window.setTimeout(() => {
        setDigits('')
        onUnlocked(unlockedConfig)
      }, 90)
    },
    [onConfigChange, onUnlocked],
  )

  const submitPin = useCallback(
    async (candidate: string) => {
      if (verifying || unlocking) return
      setVerifying(true)
      try {
        const res = await verifyPinAttempt(config, candidate, Date.now())
        setNow(Date.now())
        if (res.ok) {
          completeUnlock(res.config)
        } else {
          onConfigChange(res.config)
          setDigits('')
          setError(res.error ?? 'PIN 不正确')
          setShaking(true)
          window.setTimeout(() => setShaking(false), 420)
        }
      } finally {
        setVerifying(false)
      }
    },
    [completeUnlock, config, onConfigChange, unlocking, verifying],
  )

  const appendDigit = useCallback(
    (d: string) => {
      if (isTemporarilyLocked || verifying || unlocking) return
      const prev = digitsRef.current
      if (prev.length >= config.pinLength) return
      const next = prev + d
      digitsRef.current = next
      setError('')
      setDigits(next)
      if (next.length === config.pinLength) {
        void submitPin(next)
      } else if (next.length >= 4) {
        // Silent instant check: if a shorter valid PIN matches, unlock immediately without penalizing prefixes
        void isPinQuickMatch(config, next).then((matched) => {
          if (matched && digitsRef.current === next) {
            const unlocked = markPinSessionUnlocked(config, Date.now())
            completeUnlock(unlocked)
          }
        })
      }
    },
    [completeUnlock, config, isTemporarilyLocked, submitPin, unlocking, verifying],
  )

  const backspace = useCallback(() => {
    if (isTemporarilyLocked || verifying || unlocking) return
    setDigits((prev) => {
      const next = prev.slice(0, -1)
      digitsRef.current = next
      return next
    })
  }, [isTemporarilyLocked, unlocking, verifying])

  const clearDigits = useCallback(() => {
    if (isTemporarilyLocked || verifying || unlocking) return
    digitsRef.current = ''
    setDigits('')
    setError('')
  }, [isTemporarilyLocked, unlocking, verifying])

  useEffect(() => {
    const onKeyDown = (event: KeyboardEvent) => {
      if (event.ctrlKey || event.metaKey || event.altKey) return
      let digit: string | null = null
      if (/^\d$/.test(event.key)) {
        digit = event.key
      } else if (!event.shiftKey && /^Digit(\d)$/.test(event.code)) {
        digit = event.code.slice(5)
      } else if (/^Numpad(\d)$/.test(event.code)) {
        digit = event.code.slice(6)
      }
      if (digit !== null) {
        event.preventDefault()
        appendDigit(digit)
      } else if (event.key === 'Backspace') {
        event.preventDefault()
        backspace()
      } else if (event.key === 'Escape') {
        event.preventDefault()
        clearDigits()
      } else if (event.key === 'Enter' && digitsRef.current.length >= 4) {
        event.preventDefault()
        void submitPin(digitsRef.current)
      }
    }
    window.addEventListener('keydown', onKeyDown, true)
    return () => window.removeEventListener('keydown', onKeyDown, true)
  }, [appendDigit, backspace, clearDigits, submitPin])

  const formatCountdown = (sec: number) => {
    if (sec < 60) return `${sec} 秒`
    const m = Math.floor(sec / 60)
    const s = sec % 60
    return `${m}:${String(s).padStart(2, '0')}`
  }

  return (
    <main
      className="pin-lock-stage"
      aria-label="PIN 解锁界面"
      onClick={focusImeShield}
    >
      <input
        ref={imeShieldRef}
        type="password"
        inputMode="numeric"
        autoComplete="off"
        tabIndex={-1}
        aria-hidden="true"
        className="pin-ime-shield"
        value=""
        onChange={(e) => {
          const clean = e.target.value.replace(/\D+/g, '')
          for (const ch of clean) appendDigit(ch)
        }}
      />

      <div className="lm-lock-stage-wrap">
        <div className="lm-lock-nebula-halo" aria-hidden="true" />

        <section
          className={`pin-lock-card lm-vault-lock-card${unlocking ? ' is-unlocking' : ''}`}
        >
          <div
            className={`lm-orbital-crest${isTemporarilyLocked ? ' is-locked' : ''}${unlocking ? ' is-unlocked' : ''}`}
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

          <span className="pin-lock-eyebrow">NEBULA VAULT GUARD</span>
          <h2>{isTemporarilyLocked ? '界面已暂时锁定' : 'DeskAuth 已锁定'}</h2>
          <p className="pin-lock-sub tabular-nums">
            {isTemporarilyLocked
              ? `连续输入错误，请等待 ${formatCountdown(lockedRemainSec)} 后再试`
              : `输入 ${config.pinLength} 位数字 PIN 即刻自动解锁`}
          </p>

          <div
            className={`pin-dots${shaking ? ' is-shaking' : ''}${isTemporarilyLocked ? ' is-disabled' : ''}`}
            role="status"
            aria-label={`已输入 ${digits.length} / ${config.pinLength} 位 PIN`}
            data-testid="pin-dots"
          >
            {Array.from({ length: config.pinLength }, (_, idx) => {
              const filled = idx < digits.length
              const active = !isTemporarilyLocked && !unlocking && idx === digits.length
              return (
                <span
                  key={idx}
                  className={`pin-dot pin-slot${filled ? ' is-filled' : ''}${active ? ' is-active' : ''}${unlocking ? ' is-unlocked' : ''}`}
                >
                  <i className="pin-slot-gem" aria-hidden="true" />
                </span>
              )
            })}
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
            ) : null}
          </div>

          <div className="pin-keypad" role="group" aria-label="PIN 数字键盘">
            {['1', '2', '3', '4', '5', '6', '7', '8', '9'].map((digit) => (
              <button
                key={digit}
                type="button"
                className="pin-key aurora-sheath-hover tabular-nums"
                disabled={isTemporarilyLocked || verifying || unlocking}
                onClick={() => appendDigit(digit)}
              >
                {digit}
              </button>
            ))}
            <button
              type="button"
              className="pin-key pin-key-aux"
              disabled={isTemporarilyLocked || verifying || unlocking || digits.length === 0}
              aria-label="清空 PIN"
              onClick={clearDigits}
            >
              清空
            </button>
            <button
              type="button"
              className="pin-key aurora-sheath-hover tabular-nums"
              disabled={isTemporarilyLocked || verifying || unlocking}
              onClick={() => appendDigit('0')}
            >
              0
            </button>
            <button
              type="button"
              className="pin-key pin-key-aux"
              disabled={isTemporarilyLocked || verifying || unlocking || digits.length === 0}
              aria-label="退格"
              onClick={backspace}
            >
              <Icon name="backspace" size={16} />
            </button>
          </div>
        </section>
      </div>
    </main>
  )
}
