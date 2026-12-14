import type { ButtonHTMLAttributes, ReactNode } from "react";

export type StatusTone = "idle" | "ok" | "pending" | "warn" | "error";

export function StatusPill({
  tone = "idle",
  label,
  className = "",
  role = "status",
  dataState,
}: {
  tone?: StatusTone;
  label: ReactNode;
  className?: string;
  role?: string;
  dataState?: string;
}) {
  return (
    <div
      role={role}
      data-tone={tone}
      data-state={dataState}
      className={`lm-status-pill ${tone === "pending" ? "aurora-sheath" : ""} ${className}`.trim()}
    >
      <i aria-hidden="true" className="lm-status-dot" />
      <span>{label}</span>
    </div>
  );
}

export function AuroraButton({
  flowing = true,
  className = "",
  children,
  ...rest
}: ButtonHTMLAttributes<HTMLButtonElement> & {
  flowing?: boolean;
}) {
  return (
    <button
      {...rest}
      className={`btn-aurora-action ${flowing && !rest.disabled ? "aurora-sheath" : "aurora-sheath-hover"} ${className}`.trim()}
    >
      {children}
    </button>
  );
}

export function LuminousSwitch({
  checked,
  onChange,
  label,
  disabled,
  className = "",
}: {
  checked: boolean;
  onChange: (next: boolean) => void;
  label?: string;
  disabled?: boolean;
  className?: string;
}) {
  return (
    <button
      type="button"
      role="switch"
      aria-checked={checked}
      aria-label={label}
      disabled={disabled}
      onClick={() => onChange(!checked)}
      className={`lm-switch ${className}`.trim()}
    >
      <span aria-hidden="true" className="lm-switch-thumb" />
    </button>
  );
}

export function Segmented<T extends string>({
  options,
  value,
  onChange,
  ariaLabel,
  className = "",
}: {
  options: readonly { value: T; label: ReactNode }[];
  value: T;
  onChange: (next: T) => void;
  ariaLabel?: string;
  className?: string;
}) {
  return (
    <div role="group" aria-label={ariaLabel} className={`lm-seg ${className}`.trim()}>
      {options.map((opt) => {
        const active = opt.value === value;
        return (
          <button
            key={opt.value}
            type="button"
            aria-pressed={active}
            className={active ? "is-active aurora-sheath-calm" : ""}
            onClick={() => onChange(opt.value)}
          >
            {opt.label}
          </button>
        );
      })}
    </div>
  );
}
