import { useCallback, useState } from "react";

import CursorMenu, { pointFromElement, type MenuPoint } from "../shared/CursorMenu";

export type HeaderMenuItem = { label: string; detail?: string; disabled?: boolean; danger?: boolean; run: () => void };
export type HeaderMenuGroup = { label: string; items: HeaderMenuItem[] };

/**
 * The desktop header's rarely used tools, behind one button (ADR 0356). A tool
 * used a few times a month does not hold a place on every screen, and none of
 * them is more than one press further in than this.
 *
 * The last group stands beside the others, so the list stays short enough to
 * read at a glance.
 */
export default function HeaderMenu({ groups }: { groups: HeaderMenuGroup[] }) {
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
        <CursorMenu label="Menu" point={point} onClose={close} className="worker-menu header-menu" anchored>
          {groups.map((group) => (
            <div key={group.label} role="group" aria-label={group.label}>
              <p aria-hidden="true">{group.label}</p>
              {group.items.map((item) => (
                <button key={item.label} type="button" role="menuitem" className={item.danger ? "danger-text" : undefined} disabled={item.disabled} title={item.detail} onClick={() => { close(); item.run(); }}>{item.label}</button>
              ))}
            </div>
          ))}
        </CursorMenu>
      ) : null}
    </>
  );
}
