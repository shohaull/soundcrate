# Design tokens ported from `~/repos/website`

Source: `src/styles/global.css` (shadcn-svelte "vega" preset, `baseColor: neutral`),
`src/components/ui/button/button.svelte`.

## Defining characteristics

- **Monochrome.** Every surface and text token is pure neutral — `oklch(L 0 0)`, zero chroma.
  The only hues in the entire system are `--destructive` and the sidebar's focus ring.
- **`--radius: 0`.** Corners are square. The one exception is the button base class
  (`rounded-lg`), which resolves to `calc(var(--radius) * 0.8)` = 0.
- **Density.** Default button height is `h-8` (32px), `text-sm`, `gap-1.5`, `px-2.5`.
  Small is `h-7` (28px) / `text-[0.8rem]`. Extra small is `h-6` (24px) / `text-xs`.
- **Borders are alpha, not solid.** `--border: oklch(1 0 0 / 10%)` — a white wash over whatever
  surface is beneath, which is why nested panels stay distinguishable.
- **Type.** Satoshi (variable 300–900) for everything; Commit Mono for code/monospace numerals.
  Headings are `font-medium`/`font-semibold` with negative tracking (`-0.01em`).
- **Motion.** `transition-all`, 150ms, `cubic-bezier(0.4, 0, 0.2, 1)`. Pressed state translates
  the element 1px down (`active:translate-y-px`).

## Dark palette (the only theme we ship)

| Token | Value | oklch | Approx hex |
| --- | --- | --- | --- |
| `--background` | `oklch(0.2134 0 0)` | | `#191919` |
| `--foreground` | `oklch(0.985 0 0)` | | `#fafafa` |
| `--card` | `oklch(0.205 0 0)` | | `#171717` |
| `--card-foreground` | `oklch(0.985 0 0)` | | `#fafafa` |
| `--popover` | `oklch(0.205 0 0)` | | `#171717` |
| `--primary` | `oklch(0.922 0 0)` | | `#e5e5e5` |
| `--primary-foreground` | `oklch(0.205 0 0)` | | `#171717` |
| `--secondary` | `oklch(0.269 0 0)` | | `#262626` |
| `--muted` | `oklch(0.269 0 0)` | | `#262626` |
| `--muted-foreground` | `oklch(0.708 0 0)` | | `#a1a1a1` |
| `--accent` | `oklch(0.269 0 0)` | | `#262626` |
| `--destructive` | `oklch(0.704 0.191 22.216)` | | `#ff6467` |
| `--border` | `oklch(1 0 0 / 10%)` | | `#ffffff1a` |
| `--input` | `oklch(1 0 0 / 15%)` | | `#ffffff26` |
| `--ring` | `oklch(0.556 0 0)` | | `#737373` |
| `--sidebar` | `oklch(0.205 0 0)` | | `#171717` |
| `--sidebar-accent` | `oklch(0.269 0 0)` | | `#262626` |
| `--sidebar-ring` | `oklch(0.556 0 0)` | | `#737373` |

Secondary text uses `--muted-foreground`. Disabled state is `opacity: 0.5`.

## Component recipes

- **Button (default)**: `bg-primary text-primary-foreground`, hover `bg-primary/80`.
- **Button (outline)**: `border-border bg-background`, dark hover `bg-input/50`.
- **Button (ghost)**: transparent, hover `bg-muted/50`.
- **Button (destructive)**: `bg-destructive/20 text-destructive`, hover `bg-destructive/30`.
- **Toast/shadow**: `0 12px 32px -12px rgb(0 0 0 / 55%)`.
- **Selection**: `background: var(--foreground); color: var(--background)` (inverted block).
- **Scrollbar handle**: `muted-foreground` at 55% opacity, 80% on hover, `foreground` when
  active; 10px wide, square.

## Applying it to SoundCrate

`oklch` is not exposed by egui's `Color32`, so tokens are converted to the hex column above. Because
the site is achromatic, the soundboard's playback/error states borrow the same discipline: the
"playing" state uses `--primary` (near-white) rather than a green, and `--destructive` is the only
hue, reserved for missing files and errors.

### egui notes

- **Every radius is zero.** `Visuals` and each `WidgetVisuals` get `corner_radius = 0`, and the
  hand-drawn widgets use `CornerRadius::ZERO`, matching the site's `--radius: 0`.
- **Elevation is a ring, not a shadow.** Cards, panels and the rename dialog use a 1px border at
  `--border`/`--border-strong`; `window_shadow` and `popup_shadow` are `Shadow::NONE`.
- **Focus is a 1px `--ring` border** on the focused field; there is no other focus treatment.
- Selected list rows use `--muted`; hovered rows use `--field`. Rows are full-bleed with a
  bottom hairline, and the playing row gets a 2px near-white bar on its left edge.
- Monospace is reserved for **numerals and metadata** (durations, file paths), never body text.

## What actually shipped (`src/ui/theme.rs`)

The alpha borders are the one token that does **not** translate literally. `#ffffff1a` over
`#191919` composites to `#303030`, which reads as a hard 1px divider rather than the site's
hairline — the site gets away with it because layers are close in value and text sits far from
borders. Pre-compositing also keeps the hairline identical on every surface, instead of being
slightly lighter on `--card` than on `--background`:

| Theme token | Value | Notes |
| --- | --- | --- |
| `background` | `#191919` | page |
| `card` | `#1b1b1b` | toolbar, transport, popovers |
| `muted` / `accent` | `#262626` | selected row |
| `field` | `#202020` | text inputs, dropdown, hovered rows |
| `border` | `#2a2a2a` | pre-composited hairline |
| `border-strong` | `#383838` | hovered/active control borders |
| `foreground` | `#fafafa` | primary text |
| `muted-foreground` | `#a1a1a1` | secondary text, icons |
| `primary` | `#e5e5e5` | primary button fill, playing indicator |
| `primary-foreground` | `#171717` | text on primary |
| `destructive` | `#ff6467` | missing files, errors (the only hue) |
| `ring` | `#737373` | focused field border |

Control heights follow the site: `control-xs` 24px, `control-sm` 28px, `control-md` 32px,
`control-lg` 36px. Every radius is `0`.

### egui-specific decisions

- **Stock widgets are themed globally.** `install_style` sets `Visuals`, the per-widget
  `WidgetVisuals`, `TextStyle`s and spacing, so `TextEdit`, `ComboBox`, scrollbars and tooltips
  pick up the palette without per-widget overrides.
- **The pieces that carry the design are hand-drawn.** `widgets.rs` paints the 32px square
  buttons, the icon set (`Painter` primitives, no SVG assets or icon font), the 3px hairline
  slider with its 8px square knob, and the 52px sound rows. That keeps geometry on the token grid
  instead of egui's slightly different defaults.
- **Fixed-height text fields need an exact rect.** `TextEdit` sizes itself from its galley, so the
  search field and the rename input are placed into a pre-allocated rect with
  `UiBuilder::max_rect` / `Ui::put`.
- **Long text is elided with `TextWrapping { max_rows: 1, overflow_character: Some('…') }`**
  rather than clipped, so titles and paths end cleanly.

### Fonts

`assets/fonts/` holds static TTFs (see its README). Both families are variable fonts whose default
instances are *not* the weights we want — Satoshi defaulted to Bold and Commit Mono to ExtraLight
320 — so they are instanced and renamed before being checked in. `theme::install` embeds them with
`include_bytes!` and registers the families `Satoshi`, `Satoshi Semibold` and `Commit Mono` at
startup, keeping egui's built-in fallbacks behind them for non-Latin glyphs.
