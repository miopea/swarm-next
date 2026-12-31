import { useCallback, useEffect, useRef, useState, type KeyboardEvent } from "react";

import CursorMenu, { pointFromElement, type MenuPoint } from "../shared/CursorMenu";

export type HeaderMenuItem = { label: string; detail?: string; disabled?: boolean; danger?: boolean; run: () => void };
/** An entry that opens a side menu. `null` among its items draws a line. */
export type HeaderSideMenu = { label: string; items: (HeaderMenuItem | null)[] };
type Entry = HeaderMenuItem | HeaderSideMenu | null;

/**
 * The desktop header's rarely used tools, behind one button (ADR 0356): a
 * short menu, whose entries marked › open a side menu.
 */
export default function HeaderMenu({ entries }: { entries: Entry[] }) {
  const [point, setPoint] = useState<MenuPoint>();
  const [side, setSide] = useState<string>();
  // A side menu opened by pointing at it leaves the focus where it was. One
  // opened by a press or the keyboard takes it.
  const enter = useRef(false);
  const sideMenu = useRef<HTMLDivElement>(null);
  const close = useCallback(() => { setPoint(undefined); setSide(undefined); }, []);
  const openSide = (label: string, focus: boolean) => {
    enter.current = focus;
    setSide(label);
    if (focus) sideMenu.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
  };
  useEffect(() => {
    if (side && enter.current) sideMenu.current?.querySelector<HTMLElement>('[role="menuitem"]')?.focus();
  }, [side]);

  const item = (entry: HeaderMenuItem) => (
    <button key={entry.label} type="button" role="menuitem" className={entry.danger ? "danger-text" : undefined} disabled={entry.disabled} title={entry.detail} onClick={() => { close(); entry.run(); }}>{entry.label}</button>
  );
  const line = (index: number) => <hr key={`line-${index}`} role="separator" />;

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
          if (point) return close();
          const { x, y } = pointFromElement(event.currentTarget);
          setPoint({ x, y: y + 6 });
        }}
      >
        <svg viewBox="0 0 24 24" aria-hidden="true"><path d="M4 7h16M4 12h16M4 17h16" /></svg>
      </button>
      {point ? (
        <CursorMenu label="Menu" point={point} onClose={close} className="worker-menu header-menu" anchored>
          {entries.map((entry, index) => {
            if (!entry) return line(index);
            if (!("items" in entry)) return item(entry);
            const open = side === entry.label;
            return (
              <div key={entry.label} role="none">
                <button
                  type="button"
                  role="menuitem"
                  className="header-menu-parent"
                  aria-haspopup="menu"
                  aria-expanded={open}
                  onMouseEnter={() => { if (!open) openSide(entry.label, false); }}
                  onClick={() => openSide(entry.label, true)}
                  // The side menu stands to the left, so either arrow goes in.
                  onKeyDown={(event) => {
                    if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
                    event.preventDefault();
                    openSide(entry.label, true);
                  }}
                ><span>{entry.label}</span><span aria-hidden="true">›</span></button>
                {open ? (
                  <div
                    ref={sideMenu}
                    role="menu"
                    aria-label={entry.label}
                    className="cursor-menu worker-menu header-side-menu"
                    onKeyDown={(event: KeyboardEvent<HTMLDivElement>) => {
                      if (event.key !== "ArrowRight" && event.key !== "ArrowLeft") return;
                      event.preventDefault();
                      event.currentTarget.parentElement?.querySelector<HTMLElement>(".header-menu-parent")?.focus();
                      setSide(undefined);
                    }}
                  >{entry.items.map((child, place) => (child ? item(child) : line(place)))}</div>
                ) : null}
              </div>
            );
          })}
        </CursorMenu>
      ) : null}
    </>
  );
}
