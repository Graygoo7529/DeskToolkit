import {
  useCallback,
  useEffect,
  useMemo,
  useRef,
  useState,
  type KeyboardEvent,
  type MutableRefObject,
} from 'react'
import { createPortal } from 'react-dom'

export default function AutocompleteInput({
  value,
  onChange,
  options,
  placeholder,
  ariaLabel,
  required,
  maxLength,
  dataAutofocus,
  inputRef,
  onSelectOption,
}: {
  value: string
  onChange: (next: string) => void
  options: string[]
  placeholder?: string
  ariaLabel?: string
  required?: boolean
  maxLength?: number
  dataAutofocus?: boolean
  inputRef?: MutableRefObject<HTMLInputElement | null>
  onSelectOption?: (chosen: string) => void
}) {
  const localRef = useRef<HTMLInputElement | null>(null)
  const popRef = useRef<HTMLDivElement | null>(null)
  const [open, setOpen] = useState(false)
  const [activeIdx, setActiveIdx] = useState(0)
  const [navigated, setNavigated] = useState(false)
  const [pos, setPos] = useState({ top: 0, left: 0, width: 220 })

  const filtered = useMemo(() => {
    const q = value.trim().toLowerCase()
    const uniq = Array.from(new Set(options.filter(Boolean)))
    if (!q) return uniq.slice(0, 10)
    const starts: string[] = []
    const contains: string[] = []
    for (const item of uniq) {
      const lower = item.toLowerCase()
      if (lower.startsWith(q)) starts.push(item)
      else if (lower.includes(q)) contains.push(item)
    }
    const merged = [...starts, ...contains]
    if (merged.length === 1 && merged[0] === value) return []
    return merged.slice(0, 10)
  }, [options, value])

  const syncPosition = useCallback(() => {
    const el = localRef.current
    if (!el) return
    const parentBox = el.closest('.search-box') ?? el
    const rect = parentBox.getBoundingClientRect()
    setPos({
      top: Math.round(rect.bottom + 6),
      left: Math.max(8, Math.round(rect.left)),
      width: Math.max(180, Math.round(rect.width)),
    })
  }, [])

  useEffect(() => {
    setActiveIdx(0)
  }, [value])

  useEffect(() => {
    if (!open) return
    syncPosition()
    const onResizeOrScroll = () => syncPosition()
    const onOutside = (event: MouseEvent) => {
      const target = event.target as Node | null
      if (!target) return
      if (localRef.current?.contains(target) || popRef.current?.contains(target)) return
      setOpen(false)
      setNavigated(false)
    }
    window.addEventListener('resize', onResizeOrScroll)
    document.addEventListener('scroll', onResizeOrScroll, true)
    document.addEventListener('mousedown', onOutside)
    return () => {
      window.removeEventListener('resize', onResizeOrScroll)
      document.removeEventListener('scroll', onResizeOrScroll, true)
      document.removeEventListener('mousedown', onOutside)
    }
  }, [open, syncPosition])

  const applyChoice = (chosen: string) => {
    onChange(chosen)
    onSelectOption?.(chosen)
    setOpen(false)
    setNavigated(false)
  }

  const handleKeyDown = (event: KeyboardEvent<HTMLInputElement>) => {
    if (event.nativeEvent.isComposing) return
    if (event.key === 'ArrowDown') {
      if (filtered.length > 0) {
        event.preventDefault()
        if (!open) {
          syncPosition()
          setOpen(true)
          setActiveIdx(0)
        } else {
          setActiveIdx((idx) => (idx + 1) % filtered.length)
        }
        setNavigated(true)
      }
      return
    }
    if (event.key === 'ArrowUp') {
      if (filtered.length > 0) {
        event.preventDefault()
        if (!open) {
          syncPosition()
          setOpen(true)
          setActiveIdx(filtered.length - 1)
        } else {
          setActiveIdx((idx) => (idx - 1 + filtered.length) % filtered.length)
        }
        setNavigated(true)
      }
      return
    }
    if (
      event.key === 'Tab' &&
      !event.shiftKey &&
      open &&
      filtered.length > 0 &&
      (value.trim().length > 0 || navigated)
    ) {
      const chosen = filtered[activeIdx] ?? filtered[0]
      if (chosen && chosen !== value) {
        event.preventDefault()
        event.stopPropagation()
        applyChoice(chosen)
        return
      }
    }
    if (event.key === 'Enter' && open && filtered.length > 0 && navigated) {
      const chosen = filtered[activeIdx] ?? filtered[0]
      if (chosen) {
        event.preventDefault()
        applyChoice(chosen)
        return
      }
    }
    if (event.key === 'Escape' && open) {
      event.preventDefault()
      event.stopPropagation()
      setOpen(false)
      setNavigated(false)
    }
  }

  const showPopover = open && filtered.length > 0

  return (
    <>
      <input
        ref={(node) => {
          localRef.current = node
          if (inputRef) inputRef.current = node
        }}
        data-autofocus={dataAutofocus ? '' : undefined}
        aria-label={ariaLabel}
        aria-autocomplete="list"
        aria-expanded={showPopover}
        autoComplete="off"
        required={required}
        maxLength={maxLength}
        value={value}
        placeholder={placeholder}
        onFocus={() => {
          syncPosition()
          setOpen(true)
        }}
        onBlur={() => {
          window.setTimeout(() => {
            if (document.activeElement !== localRef.current) {
              setOpen(false)
              setNavigated(false)
            }
          }, 110)
        }}
        onChange={(e) => {
          onChange(e.target.value)
          syncPosition()
          setOpen(true)
        }}
        onKeyDown={handleKeyDown}
      />
      {showPopover &&
        createPortal(
          <div
            ref={popRef}
            role="listbox"
            aria-label={`${ariaLabel || placeholder || '输入'}建议`}
            style={{ top: pos.top, left: pos.left, width: pos.width }}
            className="autocomplete-pop glass-elev luminous-float-box is-active"
          >
            {filtered.map((item, idx) => {
              const active = idx === activeIdx
              return (
                <button
                  key={item}
                  type="button"
                  role="option"
                  aria-selected={active}
                  className={`autocomplete-option ${active ? 'is-active aurora-sheath-calm' : ''}`}
                  onMouseEnter={() => setActiveIdx(idx)}
                  onMouseDown={(e) => {
                    e.preventDefault()
                    applyChoice(item)
                  }}
                >
                  <span className="autocomplete-text">{item}</span>
                  {active && <kbd className="autocomplete-kbd">Tab</kbd>}
                </button>
              )
            })}
          </div>,
          document.body,
        )}
    </>
  )
}
