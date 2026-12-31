/**
 * The moon and stars behind the Control room's corner during Night Watch (ADR
 * 0357). It is on every page of a desktop, where only a worker's header said
 * the mode before. The moon ends a Night Watch turned on by hand. A scheduled
 * one ends by itself, so there `onEnd` is absent and the moon is only drawn.
 */
export default function NightSky({ onEnd, disabled }: { onEnd?: () => void; disabled?: boolean }) {
  const moon = <svg viewBox="0 0 24 24" aria-hidden="true"><path className="night-moon-shape" d="M15.5 3.2a9 9 0 1 0 5.3 12.6A7.6 7.6 0 0 1 15.5 3.2Z" /></svg>;
  return (
    <>
      <svg className="night-stars" viewBox="0 0 250 80" preserveAspectRatio="xMaxYMid slice" aria-hidden="true">
        <circle cx="118" cy="12" r="1.1" /><circle cx="152" cy="20" r=".8" /><circle cx="196" cy="9" r="1" />
        <circle cx="238" cy="62" r="1.1" /><circle cx="205" cy="71" r=".8" /><circle cx="60" cy="7" r=".8" />
        <path className="night-star-bright" d="m176 10 1.2 3.8 3.8 1.2-3.8 1.2-1.2 3.8-1.2-3.8-3.8-1.2 3.8-1.2Z" />
      </svg>
      {onEnd
        ? <button type="button" className="night-moon" aria-label="End Night Watch" title="End Night Watch, back to Automatic" disabled={disabled} onClick={onEnd}>{moon}</button>
        : <span className="night-moon" title="Night Watch is on its schedule, and ends by itself">{moon}</span>}
    </>
  );
}
