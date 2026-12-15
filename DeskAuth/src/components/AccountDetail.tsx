import { useEffect, useLayoutEffect, useRef, useState, type CSSProperties } from 'react'
import { AuroraButton } from '@desktoolkit/ui'
import { api } from '../api'
import {
  purposes,
  type Account,
  type AppState,
  type ContactKind,
  type ContactLookup,
  type Notify,
  type TimeStatus,
} from '../types'
import Icon from './Icon'
import Modal from './Modal'
import TotpCard from './TotpCard'

const timestamp = (value: number | null) =>
  value === null ? '暂无' : new Date(value).toLocaleString('zh-CN', { hour12: false })

export default function AccountDetail({
  account,
  onChange,
  onEdit,
  onLookup,
  onConfigureTotp,
  onRecordRecent,
  timeStatus,
  onTimeStatus,
  notify,
}: {
  account: Account
  onChange: (state: AppState) => void
  onEdit: () => void
  onLookup: (lookup: ContactLookup) => void
  onConfigureTotp: () => void
  onRecordRecent?: (accountId: string) => void
  timeStatus: TimeStatus | null
  onTimeStatus: (status: TimeStatus) => void
  notify: Notify
}) {
  const [password, setPassword] = useState<string | null>(null)
  const [busy, setBusy] = useState(false)
  const [copied, setCopied] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const [error, setError] = useState('')
  const alive = useRef(true)
  const version = useRef(0)
  const copiedTimer = useRef<number>()
  const detailScrollRef = useRef<HTMLDivElement>(null)

  useLayoutEffect(() => {
    if (detailScrollRef.current) {
      detailScrollRef.current.scrollTop = 0
    }
  }, [account.id])

  useEffect(() => {
    version.current++
    setPassword(null)
  }, [account])

  useEffect(() => {
    alive.current = true
    const hide = () => {
      version.current++
      setPassword(null)
    }
    window.addEventListener('blur', hide)
    document.addEventListener('visibilitychange', hide)
    return () => {
      alive.current = false
      version.current++
      window.clearTimeout(copiedTimer.current)
      window.removeEventListener('blur', hide)
      document.removeEventListener('visibilitychange', hide)
    }
  }, [])

  async function act(task: () => Promise<void>) {
    if (busy) return
    setBusy(true)
    try {
      await task()
    } catch (e) {
      if (alive.current) notify(String(e), true)
    } finally {
      if (alive.current) setBusy(false)
    }
  }

  async function togglePassword() {
    if (password !== null) {
      version.current++
      setPassword(null)
      return
    }
    await act(async () => {
      const request = version.current
      const value = await api.password(account.id)
      if (alive.current && request === version.current && !document.hidden) {
        setPassword(value)
        onRecordRecent?.(account.id)
        try {
          await api.copyPassword(account.id)
          if (alive.current && request === version.current) {
            setCopied(true)
            window.clearTimeout(copiedTimer.current)
            copiedTimer.current = window.setTimeout(() => setCopied(false), 1800)
            notify('密码已显示并复制')
          }
        } catch {
          /* 显示密码主动作已完成；剪贴板异常不阻塞展示 */
        }
      }
    })
  }

  async function copyPassword() {
    await act(async () => {
      await api.copyPassword(account.id)
      if (alive.current) {
        onRecordRecent?.(account.id)
        setCopied(true)
        window.clearTimeout(copiedTimer.current)
        copiedTimer.current = window.setTimeout(() => setCopied(false), 1800)
      }
    })
  }

  function contacts(kind: ContactKind) {
    const name = kind === 'phones' ? '手机号' : '邮箱'
    const items = [...account[kind]].sort((a, b) => Number(b.primary) - Number(a.primary))
    return (
      <section className="contact-section" aria-label={`关联${name}`}>
        <div className="section-heading">
          <strong>
            <Icon name={kind === 'phones' ? 'phone' : 'mail'} size={16} />
            关联{name}
            <span className="count tabular-nums">{items.length}</span>
          </strong>
          <button className="text-btn" onClick={onEdit}>
            <Icon name="edit" size={13} />
            管理
          </button>
        </div>
        {items.length ? (
          <div className="contact-list">
            {items.map((c, i) => (
              <div className="contact-card aurora-sheath-hover" key={c.id}>
                <div className="contact-card-main">
                  <div>
                    <div className="contact-card-value">
                      <span className="mono selectable">{c.value}</span>
                      {c.primary && <span className="primary-badge">主要</span>}
                    </div>
                    <div className="contact-card-labels">
                      {c.label && <span>{c.label}</span>}
                      {c.purposes.map((p) => (
                        <span className="purpose-badge" key={p}>
                          {purposes.find((item) => item.value === p)?.label}
                        </span>
                      ))}
                    </div>
                  </div>
                  <button
                    className="icon-btn"
                    disabled={busy}
                    title={`复制${name}`}
                    aria-label={`复制${name} ${i + 1}`}
                    onClick={() =>
                      void act(async () => {
                        await api.copy(c.value)
                        notify(`${name}已复制`)
                      })
                    }
                  >
                    <Icon name="copy" size={15} />
                  </button>
                  <button
                    className="icon-btn"
                    title="查询关联账户"
                    aria-label={`查询${name}关联 ${i + 1}`}
                    onClick={() => onLookup({ kind, value: c.value })}
                  >
                    <Icon name="link" size={15} />
                  </button>
                </div>
                {c.notes && <p className="contact-card-notes selectable">{c.notes}</p>}
              </div>
            ))}
          </div>
        ) : (
          <div className="contact-empty">
            <button className="text-btn" onClick={onEdit}>
              <Icon name="plus" size={14} />
              添加{name}
            </button>
          </div>
        )}
      </section>
    )
  }

  return (
    <section
      className="detail-pane"
      aria-label="账户详情"
      style={{ '--account-color': account.color } as CSSProperties}
    >
      <header className="detail-header">
        <div className="detail-header-top">
          <div className="avatar large">{account.platform.slice(0, 2)}</div>
          <div className="detail-title">
            <h2>
              <span className="detail-platform-name">{account.platform}</span>
              {account.group && <span className="tag">{account.group}</span>}
            </h2>
            <div className="detail-sub-row">
              <p className="selectable detail-identity-sub">{account.alias || account.username}</p>
              <div className="hero-vault-badges" aria-hidden="true">
                {account.totp && <span className="vault-chip is-2fa">2FA 动态保护</span>}
                {account.hasPassword && <span className="vault-chip">密钥就绪</span>}
              </div>
              {account.website && (
                <button
                  className="website-line is-inline"
                  aria-label="打开平台主页"
                  title={account.website}
                  disabled={busy}
                  onClick={() => void act(() => api.openWebsite(account.id))}
                >
                  <Icon name="link" size={11.5} />
                  <span>{account.website.replace(/^https?:\/\//i, '')}</span>
                  <Icon name="external" size={10.5} />
                </button>
              )}
              {account.tags.length > 0 && (
                <div className="account-tags is-inline">
                  {account.tags.map((t) => (
                    <span className="tag" key={t}>
                      # {t}
                    </span>
                  ))}
                </div>
              )}
            </div>
          </div>
          <button
            className={`icon-btn ${account.favorite ? 'favorited' : ''}`}
            aria-label={account.favorite ? '取消收藏' : '收藏账户'}
            disabled={busy}
            onClick={() => void act(async () => onChange(await api.favorite(account.id, !account.favorite)))}
          >
            <Icon name="star" />
          </button>
          {account.website && (
            <button
              className="btn homepage-button aurora-sheath-hover"
              title={account.website}
              disabled={busy}
              onClick={() => void act(() => api.openWebsite(account.id))}
            >
              <Icon name="external" size={14} />
              平台主页
            </button>
          )}
          <button className="btn aurora-sheath-hover" onClick={onEdit}>
            <Icon name="edit" size={14} />
            编辑
          </button>
        </div>
      </header>

      <div ref={detailScrollRef} className="detail-scroll">
        <div className="detail-focal-body">
          <div className="account-access-grid">
          <section className="credentials-card aurora-sheath-hover" aria-label="登录信息">
            <div className="section-heading">
              <strong>
                <Icon name="key" size={15} />
                登录信息
              </strong>
            </div>
            <div className="credential-row">
              <div className="credential-label">用户名</div>
              <span className="credential-value mono selectable">{account.username}</span>
              <button
                className="icon-btn"
                disabled={busy}
                aria-label="复制用户名"
                onClick={() =>
                  void act(async () => {
                    await api.copy(account.username)
                    notify('用户名已复制')
                  })
                }
              >
                <Icon name="copy" size={16} />
              </button>
            </div>
            <div className="credential-divider" />
            <div className="credential-row password-row">
              <div className="credential-label">密码</div>
              <span
                data-testid="password-value"
                className={`credential-value password-value mono selectable ${password === null ? 'masked' : 'is-revealed'}`}
              >
                {!account.hasPassword
                  ? '尚未记录'
                  : password === null
                    ? '••••••••••••'
                    : Array.from(password).map((ch, idx) => (
                        <span
                          key={idx}
                          className={
                            /\d/.test(ch)
                              ? 'pw-digit'
                              : /[A-Za-z]/.test(ch)
                                ? 'pw-alpha'
                                : 'pw-symbol'
                          }
                        >
                          {ch}
                        </span>
                      ))}
              </span>
              <button
                className="icon-btn"
                disabled={busy || !account.hasPassword}
                aria-label={password === null ? '显示密码' : '隐藏密码'}
                title={password === null ? '显示并顺带复制密码' : '隐藏密码'}
                onClick={() => void togglePassword()}
              >
                <Icon name={password === null ? 'eye' : 'hide'} size={16} />
              </button>
            </div>
            <div className="credential-actions">
              <AuroraButton
                className={`btn ${copied ? 'copied' : ''}`}
                disabled={busy || !account.hasPassword}
                onClick={() => void copyPassword()}
              >
                <Icon name={copied ? 'check' : 'copy'} size={15} />
                {copied ? '已复制' : '复制密码'}
              </AuroraButton>
            </div>
          </section>

          <TotpCard
            id={account.id}
            config={account.totp ?? null}
            timeStatus={timeStatus}
            onTimeStatus={onTimeStatus}
            onConfigure={onConfigureTotp}
            onRecordRecent={onRecordRecent}
            notify={notify}
          />
          </div>

          <div className="contacts-grid">
            {contacts('phones')}
            {contacts('emails')}
          </div>

          {account.notes && (
            <section className="notes-section">
              <div className="section-heading">
                <strong>
                  <Icon name="book" size={14} />
                  账户备注
                </strong>
              </div>
              <p className="notes selectable">{account.notes}</p>
            </section>
          )}
        </div>

        <footer className="detail-footer-bar tabular-nums">
          <div className="detail-timestamps-inline">
            <span>
              <em>创建</em> {timestamp(account.createdAt)}
            </span>
            <i aria-hidden="true" />
            <span>
              <em>更新</em> {timestamp(account.updatedAt)}
            </span>
            <i aria-hidden="true" />
            <span>
              <em>密钥更新</em>{' '}
              {account.hasPassword ? timestamp(account.passwordUpdatedAt) : '尚未记录'}
            </span>
          </div>
          <button
            className="text-btn danger"
            onClick={() => {
              setDeleting(true)
              setError('')
            }}
          >
            <Icon name="trash" size={13.5} />
            删除账户
          </button>
        </footer>
      </div>

      {deleting && (
        <Modal title="删除账户" onClose={() => setDeleting(false)} busy={busy}>
          <p className="confirm-message">
            确定删除 <strong>{account.platform} · {account.username}</strong>
            ？此账户的本地密码、手机号、邮箱和 2FA 配置会一并移除，平台上的账户不受影响。
          </p>
          {error && (
            <p className="form-error" role="alert">
              {error}
            </p>
          )}
          <div className="modal-actions">
            <button className="btn" disabled={busy} onClick={() => setDeleting(false)}>
              取消
            </button>
            <button
              className="btn danger-solid"
              disabled={busy}
              onClick={async () => {
                if (busy) return
                setBusy(true)
                try {
                  const next = await api.delete(account.id)
                  onChange(next)
                  notify('账户已删除')
                } catch (e) {
                  if (alive.current) setError(String(e))
                } finally {
                  if (alive.current) setBusy(false)
                }
              }}
            >
              确认删除
            </button>
          </div>
        </Modal>
      )}
    </section>
  )
}
