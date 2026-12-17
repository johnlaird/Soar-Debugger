import { useEffect, useRef, useState } from "react";
import {
  BACKGROUNDS,
  DEFAULT_APPEARANCE,
  FONT_SIZES,
  FONTS,
  TRACE_FONTS,
  applyAppearance,
  saveAppearance,
  type Appearance,
} from "./appearance";

/**
 * The Appearance settings: background colour, interface font, trace font and
 * font size. Each change applies at once and is saved in the configuration
 * file. On the connect panel it is a menu behind a button; in the Settings
 * layout (`inline`) it is a section of its own.
 */
export function AppearanceMenu({
  value,
  onChange,
  inline = false,
}: {
  value: Appearance;
  onChange: (a: Appearance) => void;
  inline?: boolean;
}) {
  const [open, setOpen] = useState(false);
  const [savedTo, setSavedTo] = useState<string | null>(null);
  const box = useRef<HTMLDivElement>(null);
  useEffect(() => {
    if (!open) return;
    const close = (e: MouseEvent) => !box.current?.contains(e.target as Node) && setOpen(false);
    const esc = (e: KeyboardEvent) => e.key === "Escape" && setOpen(false);
    document.addEventListener("mousedown", close);
    document.addEventListener("keydown", esc);
    return () => {
      document.removeEventListener("mousedown", close);
      document.removeEventListener("keydown", esc);
    };
  }, [open]);

  const set = (patch: Partial<Appearance>) => {
    const next = { ...value, ...patch };
    applyAppearance(next);
    onChange(next);
    void saveAppearance(next).then(setSavedTo);
  };

  const controls = (
    <>
      <div>
        Background
        <div className="swatches" role="group" aria-label="Background">
          {BACKGROUNDS.map((b) => (
            <button
              key={b.name}
              type="button"
              title={b.name}
              aria-label={b.name}
              aria-pressed={value.background === b.name}
              style={{ background: `linear-gradient(${b.tint}, ${b.canvas})` }}
              onClick={() => set({ background: b.name })}
            />
          ))}
        </div>
      </div>
      <label>
        Font
        <select value={value.font} onChange={(e) => set({ font: e.target.value })}>
          {FONTS.map((f) => (
            <option key={f.name}>{f.name}</option>
          ))}
        </select>
      </label>
      <label>
        Trace font
        <select value={value.traceFont} onChange={(e) => set({ traceFont: e.target.value })}>
          {TRACE_FONTS.map((f) => (
            <option key={f.name}>{f.name}</option>
          ))}
        </select>
      </label>
      <label>
        Font size
        <select value={value.fontSize} onChange={(e) => set({ fontSize: Number(e.target.value) })}>
          {FONT_SIZES.map((n) => (
            <option key={n} value={n}>
              {n}
            </option>
          ))}
        </select>
      </label>
      <button type="button" onClick={() => set(DEFAULT_APPEARANCE)}>
        Reset to defaults
      </button>
      {savedTo && <p className="muted">Saved in {savedTo}</p>}
    </>
  );

  if (inline)
    return (
      <section className="panel appearance-panel" aria-label="Appearance">
        <h2>Appearance</h2>
        {controls}
      </section>
    );
  return (
    <div className="appearance" ref={box}>
      <button type="button" aria-expanded={open} aria-haspopup="dialog" onClick={() => setOpen(!open)}>
        Appearance
      </button>
      {open && (
        <div className="appearance-menu" role="dialog" aria-label="Appearance">
          {controls}
        </div>
      )}
    </div>
  );
}
