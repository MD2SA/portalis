# gpui-visual

Static GPUI 0.3 visual spike for the gp-tui desktop frontend.

This crate is a **design prototype**, not the production app. It has no config
loading, backend client, tray integration or VPN calls. All server names,
gateways and durations are mock data. It does not touch the root `gp-tui`
package or the production `gp-gui` crate.

## Run

```bash
# Home, disconnected
cargo run --manifest-path prototype/gpui-visual/Cargo.toml

# Home, connected variant
cargo run --manifest-path prototype/gpui-visual/Cargo.toml -- --connected

# Settings directly (for screenshots)
cargo run --manifest-path prototype/gpui-visual/Cargo.toml -- --settings
```

Compile-check only, without opening a window:

```bash
cargo check --manifest-path prototype/gpui-visual/Cargo.toml
cargo fmt --manifest-path prototype/gpui-visual/Cargo.toml --check
```

## What is in the spike

- **Home / 360x500** — custom header, circular status orb with concentric rings
  and orbit dots, state label, gateway chip, `Server address` row, `Portal`
  selector, boxed hostname field, primary Connect action, About/Logs footer.
- **Home / connected** — green orb, `Connected`, static session chip
  (`00:04:20`), raised Gateway/Server card with a copy affordance, and a gray
  Disconnect button. Clicking the orb, Connect or Disconnect swaps the static
  variants.
- **Settings / 1150x860** — 236 px sidebar with all seven reference categories,
  active-item accent, scrollable content pane, grouped cards with title /
  description / control rows, auto-save indicator, footer bar. General,
  Connection, HIP, Authentication, SSL/TLS, License and About all have designed
  content.
- **Overflow and help popovers** — open from the Home header. Overflow → Settings
  opens the Settings window.

Only the sidebar, the Connect/Disconnect/orb state, the toggle switches and the
segmented routing/gateway controls mutate local mock state. Dropdowns, text
values and action buttons are visual stand-ins.

## Visual tokens

| Token | Value |
|---|---|
| background | `#18181b` |
| surface | `#202024` |
| surface raised | `#27272a` |
| border | `#3f3f46` |
| text | `#f4f4f5` |
| muted | `#a1a1aa` |
| accent blue | `#3b82f6` |
| success | `#22c55e` |
| warning | `#eab308` |
| error | `#ef4444` |

`src/theme.rs` is the single source of truth. Hover shades and translucent
warning/success backgrounds are derived from these tokens, not new palette
entries.

Fonts: bundled **Inter** (Regular/Medium/SemiBold/Bold), SIL OFL. Icons:
**Lucide** line icons, ISC. Both are open source and unrelated to GP Connect
artwork.

## Implementation notes

Worked well:

- `Application::with_platform` via `gpui_platform::application()`, with
  `gpui_platform` features `wayland` + `x11`.
- `.with_assets()` and a tiny embedded `AssetSource` for SVG icons; SVGs are
  tinted with `.text_color()` and use `stroke="currentColor"`.
- Flexbox styling mirrors Tailwind: `flex`, `flex_col`, `items_center`,
  `justify_between`, `gap_*`, `px_*`, `rounded`, `border_1`, `hover`, `when`.
- Absolute positioning inside a relative root is enough for menus, popovers and
  orbit dots; no anchored overlay API needed for this prototype.
- `cx.listener` cleanly wires view state into click handlers; `cx.notify()`
  drives re-render without a virtual DOM.
- Two windows with different fixed sizes, `WindowBackgroundAppearance::Opaque`,
  and per-window titles. `window_min_size` + `is_resizable` constrain Home.
- Bundled fonts keep metrics identical across machines; `text_system().add_fonts`
  runs before the first window opens.

Friction / notes for production:

- GPUI 0.3 is new and pre-1.0; pin `gpui` and `gpui_platform` to exact minor
  versions. Linux builds pull the Wayland/X11/wgpu stack and are heavy.
- There is no unit for letter spacing in the fluent style API, so uppercase
  sidebar labels rely on size and color alone.
- The text field in Home is a styled box, not a real `TextInput`. Production
  should use the GPUI input element plus config-backed state.
- Popovers are absolutely positioned inside a fixed-size Home window. A resizable
  production window should use `anchored`/deferred overlays and dismiss on
  outside click at the window level.
- Theme selection is fixed to Dark in this spike; a light palette is a separate
  design pass rather than a toggle that silently does nothing.
- GPUI's window decorations are platform-managed on Linux. The custom in-app
  header is intentionally not a replacement for the WM titlebar.

## Production reuse

Copy or adapt:

- `src/theme.rs` tokens and derived interaction colors.
- The fonts/SVG `AssetSource` pattern and Lucide icon list.
- `setting_row`, `section_heading`, `card`, `toggle`, `segmented`, `select_box`
  and `ghost_button` primitives from `src/ui.rs`.
- The Settings sidebar shell (active accent bar, grouping, scroll pane, footer).
- The Home orb/ring composition, status chip, server card and primary button
  hierarchy.
- Window sizing/positioning helpers from `src/main.rs`.

Replace before shipping:

- All mock rows and values with `Config`-backed state.
- Connect/Disconnect handlers with the existing client/connection modules.
- `Auto-saved`/footer copy once persistence is real.
- Fixed Home bounds with a display-aware clamp; keep 360x500 as the default.
- Prototype-only `--connected` / `--settings` flags.

## Third-party notices

- Inter — Copyright Rasmus Andersson, SIL Open Font License 1.1
  (`assets/fonts/LICENSE-Inter.txt`).
- Lucide — ISC License (`assets/icons/LICENSE-Lucide.txt`).
- GPUI — Apache-2.0, © Zed Industries.

This project is unofficial and not affiliated with Palo Alto Networks.
