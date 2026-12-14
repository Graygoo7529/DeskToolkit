/**
 * Decorative GPU-composited motion layers for Luminous stage backdrops
 * (`starfield` 4-cohort 180°-anti-phase scintillation, `aurora` curtains)
 * and the persistent 1px architectural top crest beneath TopBar.
 */
export function StageBackdropFx() {
  return (
    <div aria-hidden="true" className="stage-fx-host">
      <div className="stage-fx-a" />
      <div className="stage-fx-b" />
      <div className="stage-fx-c" />
      <div className="stage-fx-d" />
    </div>
  );
}

export function StageCrest({ active = false }: { active?: boolean }) {
  return (
    <div
      aria-hidden="true"
      className="stage-crest"
      data-active={active ? "true" : "false"}
    />
  );
}
