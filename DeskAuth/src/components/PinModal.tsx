import { useState } from 'react'
import { AuroraButton } from '@desktoolkit/ui'
import Modal from './Modal'
import Icon from './Icon'
import {
  IDLE_OPTIONS,
  clearPinConfig,
  hashPin,
  setupPin,
  writePinConfig,
  type PinLockConfig,
} from '../pinLock'
import type { Notify } from '../types'

export default function PinModal({
  config,
  onChange,
  onLockNow,
  onClose,
  notify,
}: {
  config: PinLockConfig
  onChange: (next: PinLockConfig) => void
  onLockNow: () => void
  onClose: () => void
  notify: Notify
}) {
  const [currentPin, setCurrentPin] = useState('')
  const [newPin, setNewPin] = useState('')
  const [confirmPin, setConfirmPin] = useState('')
  const [idleMinutes, setIdleMinutes] = useState(config.idleMinutes)
  const [mode, setMode] = useState<'manage' | 'change' | 'disable'>(
    config.enabled ? 'manage' : 'change',
  )
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')

  const verifyCurrent = async (): Promise<boolean> => {
    if (!config.enabled) return true
    const digest = await hashPin(currentPin, config.salt)
    if (digest !== config.pinHash) {
      setError('当前 PIN 不正确')
      return false
    }
    return true
  }

  const handleSavePin = async () => {
    setError('')
    if (!/^\d{4,8}$/.test(newPin)) {
      setError('请输入 4 至 8 位纯数字 PIN')
      return
    }
    if (newPin !== confirmPin) {
      setError('两次输入的 PIN 不一致')
      return
    }
    setBusy(true)
    try {
      if (!(await verifyCurrent())) return
      const next = await setupPin(newPin, idleMinutes)
      onChange(next)
      notify(config.enabled ? '界面 PIN 已更新' : '已启用前端 PIN 界面锁')
      onClose()
    } catch (e) {
      setError(String(e))
    } finally {
      setBusy(false)
    }
  }

  const handleSaveIdleOnly = () => {
    const next = writePinConfig({ ...config, idleMinutes })
    onChange(next)
    notify('自动锁定策略已保存')
    onClose()
  }

  const handleDisable = async () => {
    setError('')
    setBusy(true)
    try {
      if (!(await verifyCurrent())) return
      onChange(clearPinConfig())
      notify('已关闭前端 PIN 界面锁')
      onClose()
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal title="前端 PIN 界面锁" onClose={onClose} busy={busy}>
      <div className="notice">
        <Icon name="shield" size={16} />
        <div>
          <strong>轻量前端视图保护</strong>：用于长期未打开或重新启动应用时防止他人误看界面，连续输错会自动暂时锁定；不加密底层{' '}
          <code>accounts/*.json</code> 文件。
        </div>
      </div>

      {config.enabled && mode === 'manage' && (
        <>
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
            <span className="hint">
              当前已启用 {config.pinLength} 位数字 PIN。重新启动应用或超过设定时长未操作时将要求输入 PIN。
            </span>
          </label>

          <div className="pin-manage-actions">
            <button
              type="button"
              className="btn"
              onClick={() => {
                onClose()
                onLockNow()
              }}
            >
              <Icon name="lock" size={14} />
              立即锁定界面
            </button>
            <button
              type="button"
              className="btn"
              onClick={() => {
                setError('')
                setCurrentPin('')
                setNewPin('')
                setConfirmPin('')
                setMode('change')
              }}
            >
              修改 PIN
            </button>
            <button
              type="button"
              className="text-btn danger"
              onClick={() => {
                setError('')
                setCurrentPin('')
                setMode('disable')
              }}
            >
              关闭 PIN 锁
            </button>
          </div>

          <div className="modal-actions">
            <button className="btn" onClick={onClose}>
              取消
            </button>
            <AuroraButton className="btn primary" onClick={handleSaveIdleOnly}>
              保存设置
            </AuroraButton>
          </div>
        </>
      )}

      {mode === 'change' && (
        <>
          {config.enabled && (
            <label className="field">
              <span>当前 PIN</span>
              <input
                data-autofocus
                aria-label="当前 PIN"
                type="password"
                inputMode="numeric"
                maxLength={8}
                value={currentPin}
                onChange={(e) => setCurrentPin(e.target.value.replace(/\D/g, ''))}
                placeholder="输入当前数字 PIN"
              />
            </label>
          )}
          <div className="field-grid">
            <label className="field">
              <span>新 PIN（4–8 位数字）</span>
              <input
                data-autofocus={!config.enabled ? true : undefined}
                aria-label="新 PIN"
                type="password"
                inputMode="numeric"
                maxLength={8}
                value={newPin}
                onChange={(e) => setNewPin(e.target.value.replace(/\D/g, ''))}
                placeholder="例如 2580"
              />
            </label>
            <label className="field">
              <span>确认新 PIN</span>
              <input
                aria-label="确认新 PIN"
                type="password"
                inputMode="numeric"
                maxLength={8}
                value={confirmPin}
                onChange={(e) => setConfirmPin(e.target.value.replace(/\D/g, ''))}
                placeholder="再次输入数字 PIN"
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
            {config.enabled && (
              <button className="btn" disabled={busy} onClick={() => setMode('manage')}>
                返回
              </button>
            )}
            <button className="btn" disabled={busy} onClick={onClose}>
              取消
            </button>
            <AuroraButton
              className="btn primary"
              disabled={busy || newPin.length < 4 || confirmPin.length < 4}
              onClick={() => void handleSavePin()}
            >
              {config.enabled ? '更新 PIN' : '启用 PIN 锁'}
            </AuroraButton>
          </div>
        </>
      )}

      {mode === 'disable' && (
        <>
          <label className="field">
            <span>验证当前 PIN 以关闭界面锁</span>
            <input
              data-autofocus
              aria-label="当前 PIN"
              type="password"
              inputMode="numeric"
              maxLength={8}
              value={currentPin}
              onChange={(e) => setCurrentPin(e.target.value.replace(/\D/g, ''))}
              placeholder="输入当前数字 PIN"
            />
          </label>
          {error && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
          <div className="modal-actions">
            <button className="btn" disabled={busy} onClick={() => setMode('manage')}>
              返回
            </button>
            <button
              className="btn danger-solid"
              disabled={busy || currentPin.length < 4}
              onClick={() => void handleDisable()}
            >
              确认关闭 PIN 锁
            </button>
          </div>
        </>
      )}
    </Modal>
  )
}
