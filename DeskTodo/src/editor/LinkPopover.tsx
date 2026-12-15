import { useEffect, useState } from "react";
import { createPortal } from "react-dom";
import Icon from "../Icons";
import { openExternalLink } from "../storage";

export interface LinkTarget {
  url: string;
  label?: string;
  rect: { left: number; top: number; bottom: number; width: number };
}

function extractDomain(url: string): string {
  try {
    const parsed = new URL(url);
    if (parsed.protocol === "mailto:") return parsed.pathname;
    return parsed.hostname;
  } catch {
    return url.slice(0, 32);
  }
}

export default function LinkPopover({
  target,
  onMouseEnter,
  onMouseLeave,
  onClose,
}: {
  target: LinkTarget;
  onMouseEnter: () => void;
  onMouseLeave: () => void;
  onClose: () => void;
}) {
  const [copied, setCopied] = useState(false);

  useEffect(() => {
    setCopied(false);
  }, [target.url]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const cardWidth = 340;
  const placeAbove = target.rect.bottom + 98 > window.innerHeight && target.rect.top > 100;
  const left = Math.max(12, Math.min(target.rect.left, window.innerWidth - cardWidth - 14));
  const top = placeAbove ? Math.max(12, target.rect.top - 84) : target.rect.bottom + 7;
  const domain = extractDomain(target.url);

  const handleCopy = async () => {
    try {
      await navigator.clipboard.writeText(target.url);
      setCopied(true);
      window.setTimeout(() => setCopied(false), 1600);
    } catch {
      /* noop */
    }
  };

  const handleOpen = () => {
    void openExternalLink(target.url);
    onClose();
  };

  return createPortal(
    <div
      role="dialog"
      aria-label="链接详情"
      className="link-popover glass-elev luminous-float-box"
      style={{ position: "fixed", left, top, width: cardWidth, zIndex: 95 }}
      onMouseEnter={onMouseEnter}
      onMouseLeave={onMouseLeave}
      onMouseDown={(e) => {
        e.preventDefault();
        e.stopPropagation();
      }}
    >
      <div className="link-popover-head">
        <span className="link-domain-badge">
          <Icon name="globe" size={12} />
          <span>{domain}</span>
        </span>
        <div className="link-popover-actions">
          <button
            type="button"
            className={`link-action-btn ${copied ? "is-copied" : ""}`}
            aria-label="复制链接"
            onClick={() => void handleCopy()}
          >
            <Icon name={copied ? "check" : "copy"} size={13} />
            <span>{copied ? "已复制" : "复制链接"}</span>
          </button>
          <button
            type="button"
            className="link-action-btn is-primary aurora-sheath-hover"
            aria-label="外部浏览器打开"
            onClick={handleOpen}
          >
            <Icon name="external" size={12.5} />
            <span>打开</span>
          </button>
        </div>
      </div>
      <div className="link-popover-url" title={target.url}>
        {target.url}
      </div>
    </div>,
    document.body,
  );
}
