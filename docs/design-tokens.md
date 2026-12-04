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

`oklch` is not available in Slint, so tokens are converted to the hex column above. Because the
site is achromatic, the soundboard's playback/error states borrow the same discipline: the
"playing" state uses `--primary` (near-white) rather than a green, and `--destructive` is the
only hue, reserved for missing files and errors.

### Slint-specific notes

- `--radius` is declared **only** in `:root` (`0`) and is not overridden by `.dark`, so every
  derived radius (`--radius-sm` … `--radius-4xl`) computes to `0`. All `rounded-*` classes in the
  components therefore render square. SoundCrate sets every radius token to `0` for the same look.
- **Elevation is a ring, not a shadow.** Cards and dialogs use `ring-1 ring-foreground/10`, i.e. a
  1px `--foreground` at 10% — visually identical to `--border`. Only floating chrome (toasts) uses
  a real shadow: `0 12px 32px -12px rgb(0 0 0 / 55%)`.
- **Focus is a 3px ring** at `--ring` 50%, offset inset. There is no other focus treatment.
- Selected list rows use `bg-muted`; hover uses `bg-muted/60`. SoundCrate maps these to
  `--accent` and a 60%-alpha accent respectively.
- Monospace is reserved for **numerals and metadata** (durations, file paths), never body text.

## What actually shipped (`ui/theme.slint`)

The alpha borders are the one token that does **not** translate literally. `#ffffff1a` over
`#191919` composites to `#303030`, which reads as a hard 1px divider rather than the site's
hairline — the site gets away with it because layers are close in value and text sits far from
borders. Slint also blends alpha colours less predictably across renderers, so the borders are
pre-composited against the surface they sit on:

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

### Slint-specific constraints found while building it

- **Stock widgets cannot be themed.** `Slider`, `ComboBox`, and `LineEdit` paint with the
  platform widget style and ignore the theme entirely — a `LineEdit` inside a `#202020`
  `Rectangle` still draws a light `#cecece` box over it. The seek bar, volume slider, device
  dropdown, and text fields are therefore hand-drawn. Text input uses the raw `TextInput`
  primitive, which does accept `color`/`font-family`/`selection-*`.
- **`HorizontalLayout` inside a fixed-height `Rectangle` stretches its children** to the full
  height and clips text. Wrap it in a `VerticalLayout` with padding so the row has an intrinsic
  height.
- **`pointer-event` carries no coordinates** — use the `TouchArea`'s live `mouse-x`/`mouse-y`.
- **No imperative `for` in functions**; index-based lookup loops are not available either, so
  values the UI needs are passed in as properties.

### Fonts

`ui/fonts/` holds static TTFs (see its README). Both families are variable fonts whose default
instances are *not* the weights we want — Satoshi defaulted to Bold and Commit Mono to
ExtraLight 320 — so they are instanced and renamed before being checked in. Slint loads them
through `import "./fonts/Foo.ttf";` in `theme.slint` and refers to them by family name
(`Satoshi`, `Commit Mono`). `font-family: "monospace"` and `"sans-serif"` fall back to
whatever the OS provides and will not match the site.
