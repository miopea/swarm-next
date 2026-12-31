import { useCallback, useState } from "react";

import CursorMenu, { pointFromElement, type MenuPoint } from "../shared/CursorMenu";

export type HeaderMenuItem = { label: string; detail?: string; disabled?: boolean; run: () => void };

/**
 * The desktop header's rarely used tools, behind one button (ADR 0356). A tool
 * used a few times a month does not hold a place on every screen.
 */
export default function HeaderMenu({ items }: { items: HeaderMenuItem[] }) {
  const [point, setPoint] = useState<MenuPoint>();
  const close = useCallback(() => setPoint(undefined), []);
  return (
    <>
      <button
        type="button"
        className="icon-button header-menu-button"
        aria-label="Menu"
        aria-haspopup="menu"
        aria-expanded={point !== undefined}
        // The menu closes itself on a press anywhere outside it, this button
        // included, so the press that closes it must not open it again.
        onPointerDown={(event) => { if (point) { event.preventDefault(); event.stopPropagation(); } }}
        onClick={(event) => {
          const { x, y } = pointFromElement(event.currentTarget);
          setPoint((open) => (open ? undefined : { x, y: y + 6 }));
        }}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16" /></svg>
      </button>
      {point ? (
        <CursorMenu label="Menu" point={point} onClose={close} className="worker-menu" anchored>
          {items.map((item) => (
            <button key={item.label} type="button" role="menuitem" disabled={item.disabled} title={item.detail} onClick={() => { close(); item.run(); }}>{item.label}</button>
          ))}
        </CursorMenu>
      ) : null}
    </>
  );
}
