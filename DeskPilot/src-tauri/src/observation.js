// Scoped to this document. Resilient to smooth scroll, lazy overlays, and SPA input updates.
(function observe(nodes, id) {
  const pageScope = () => {
    if (location.origin && location.pathname) {
      return location.origin + location.pathname;
    }
    return String(location.href || "").split(/[?#]/)[0];
  };
  const originPath = pageScope();
  const refs = new Map();
  const label = el => el.getAttribute("aria-label") || el.placeholder ||
    el.innerText || el.getAttribute("title") || el.name || "";
  const vw = Math.max(
    (typeof innerWidth === "number" ? innerWidth : window.innerWidth) || 1,
    1,
  );
  const vh = Math.max(
    (typeof innerHeight === "number" ? innerHeight : window.innerHeight) || 1,
    1,
  );

  nodes.forEach((el, i) => {
    const r = el.getBoundingClientRect();
    const u = Math.max(0.01, Math.min(0.99, (r.left + r.width / 2) / vw));
    const v = Math.max(0.01, Math.min(0.99, (r.top + r.height / 2) / vh));
    refs.set("e" + (i + 1), {
      el,
      name: label(el),
      role: el.getAttribute("role") || el.type || el.tagName,
      u,
      v,
    });
  });

  const target = {
    id,
    valid: () => window.__cuaObserved === target &&
      document.visibilityState !== "hidden" &&
      pageScope() === originPath,
    get(ref) {
      const entry = refs.get(ref);
      if (!entry || !target.valid()) return null;
      const { el } = entry;
      if (!el || !el.isConnected || el.disabled) return null;
      return el;
    },
    fallback(ref) {
      const entry = refs.get(ref);
      if (!entry || pageScope() !== originPath) return null;
      return { u: entry.u, v: entry.v, name: entry.name };
    },
  };
  window.__cuaObserved = target;
  return target;
})
