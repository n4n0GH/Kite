# What kweb supports

kweb is Kite's own engine (docs/kweb.md). This page lists which CSS properties and which kinds
of `<input>` it has. It is written by `docs/kweb-status/make.py`; change that, not this file.

- ✅ **Supported**: kweb takes it, and nothing is known to be missing.
- ⚠ **Partial**: part of it works; the note says which.
- ❌ **Not supported**.

## Form controls

Where a page does not style them, kweb draws form controls as the desktop does (Breeze), in the
desktop's accent colour: `crates/kite/src/css/kweb-controls.css`, a style sheet of the user agent's,
so whatever a page's own style sheet says of a control wins, a reset's included, and `appearance: none`
takes all of it away. (Settings → Browsing: "In kweb, draw buttons, fields and check boxes as the desktop does".)

### Kinds of `<input>`

| `type` | Status | |
|---|---|---|
| text, search, tel, url, email, password | ✅ Supported | Typing, selection, clipboard, `maxlength`, `pattern`, `placeholder`. A search field has no button to clear it. |
| number | ✅ Supported | Spin buttons and the arrow keys step by `step`. |
| range | ✅ Supported | Dragged with the mouse, stepped with the arrow keys. |
| checkbox, radio | ✅ Supported | With `indeterminate`, groups, `required`. |
| color | ✅ Supported | The desktop's colour dialog. Colours with alpha or in display-p3 (`alpha`, `colorspace`) are taken as values; the dialog picks sRGB without alpha. |
| date, time, datetime-local, month, week | ✅ Supported | Shown in the desktop's own date and time formats, in parts that are typed, stepped with the arrow keys and cleared one by one; a calendar or clock opens with the button, with Space, and with `showPicker()`. `min` and `max` limit the calendar. |
| file | ⚠ Partial | Kite's file dialog, one file or several, `accept`. Not a folder (`webkitdirectory`). |
| submit, reset, button | ✅ Supported | Enter in a field sends its form. |
| image | ⚠ Partial | Sends the form with the place of the click. Without a picture it shows nothing, where its `alt` text belongs. |
| hidden | ✅ Supported |  |

### What goes with them

| | Status | |
|---|---|---|
| `list` with `<datalist>` | ⚠ Partial | `input.list` is there; suggestions are not shown under the field. |
| `popovertarget`, `popovertargetaction` | ✅ Supported | Since 2026-12-16, with the popover API. `popover="hint"` is read as "manual", as in Firefox. |
| `:default` on a form's default button | ❌ Not supported | Matches boxes that start out ticked only. |
| `autocomplete` | ⚠ Partial | Read as the standard has it; kweb fills nothing in (Kite's own form fill does not reach kweb's pages yet). |
| `showPicker()` | ✅ Supported | For colour, file, date and time inputs, after something the user did. |
| `<select multiple>`, `<select size>` | ⚠ Partial | Shown as a drop-down list that takes several, not as a list box in the page. |

By script, the kinds of input do what the HTML Standard says in 359 of 363 checks
(`target/kite-test/site/inputs1.html`: the type, what a value is cleaned to, values as numbers and
dates, steps, validity, selection, what a form sends, the pseudo-classes); the four are the last three
rows above and `webkitdirectory`.

## CSS properties

503 properties: 468 supported, 11 partial, 24 not supported.

The list is every property that kweb or Chromium (QtWebEngine, Kite's other engine) knows, as the
engines themselves report them. A property kweb knows is listed as supported unless something is
known to be missing: it has not each been tested on its own. Tested, feature by feature, kweb has 69 %
of browserscore.dev (docs/kweb.md). kweb does not print, which the notes on page breaks are about.
You can take it that a shorthand is supported where its longhands are, and the other way round.

### Display and position

| Property | Status | |
|---|---|---|
| `bottom` | ✅ Supported |  |
| `box-sizing` | ✅ Supported |  |
| `clear` | ✅ Supported |  |
| `contain` | ✅ Supported |  |
| `contain-intrinsic-block-size` | ✅ Supported |  |
| `contain-intrinsic-height` | ✅ Supported |  |
| `contain-intrinsic-inline-size` | ✅ Supported |  |
| `contain-intrinsic-size` | ✅ Supported |  |
| `contain-intrinsic-width` | ✅ Supported |  |
| `container` | ✅ Supported |  |
| `container-name` | ✅ Supported |  |
| `container-type` | ✅ Supported |  |
| `content-visibility` | ✅ Supported |  |
| `display` | ✅ Supported |  |
| `float` | ✅ Supported |  |
| `inset` | ✅ Supported |  |
| `inset-block` | ✅ Supported |  |
| `inset-block-end` | ✅ Supported |  |
| `inset-block-start` | ✅ Supported |  |
| `inset-inline` | ✅ Supported |  |
| `inset-inline-end` | ✅ Supported |  |
| `inset-inline-start` | ✅ Supported |  |
| `isolation` | ✅ Supported |  |
| `left` | ✅ Supported |  |
| `overflow` | ✅ Supported |  |
| `overflow-anchor` | ✅ Supported |  |
| `overflow-block` | ✅ Supported |  |
| `overflow-clip-margin` | ✅ Supported |  |
| `overflow-inline` | ✅ Supported |  |
| `overflow-wrap` | ✅ Supported |  |
| `overflow-x` | ✅ Supported |  |
| `overflow-y` | ✅ Supported |  |
| `position` | ✅ Supported |  |
| `right` | ✅ Supported |  |
| `top` | ✅ Supported |  |
| `visibility` | ✅ Supported |  |
| `z-index` | ✅ Supported |  |
| `zoom` | ✅ Supported |  |

### Sizing

| Property | Status | |
|---|---|---|
| `aspect-ratio` | ✅ Supported |  |
| `block-size` | ✅ Supported |  |
| `field-sizing` | ✅ Supported |  |
| `height` | ✅ Supported |  |
| `inline-size` | ✅ Supported |  |
| `interpolate-size` | ✅ Supported |  |
| `max-block-size` | ✅ Supported |  |
| `max-height` | ✅ Supported |  |
| `max-inline-size` | ✅ Supported |  |
| `max-width` | ✅ Supported |  |
| `min-block-size` | ✅ Supported |  |
| `min-height` | ✅ Supported |  |
| `min-inline-size` | ✅ Supported |  |
| `min-width` | ✅ Supported |  |
| `resize` | ✅ Supported |  |
| `width` | ✅ Supported |  |

### Margins, padding, borders and outlines

| Property | Status | |
|---|---|---|
| `border` | ✅ Supported |  |
| `border-block` | ✅ Supported |  |
| `border-block-color` | ✅ Supported |  |
| `border-block-end` | ✅ Supported |  |
| `border-block-end-color` | ✅ Supported |  |
| `border-block-end-style` | ✅ Supported |  |
| `border-block-end-width` | ✅ Supported |  |
| `border-block-start` | ✅ Supported |  |
| `border-block-start-color` | ✅ Supported |  |
| `border-block-start-style` | ✅ Supported |  |
| `border-block-start-width` | ✅ Supported |  |
| `border-block-style` | ✅ Supported |  |
| `border-block-width` | ✅ Supported |  |
| `border-bottom` | ✅ Supported |  |
| `border-bottom-color` | ✅ Supported |  |
| `border-bottom-left-radius` | ✅ Supported |  |
| `border-bottom-right-radius` | ✅ Supported |  |
| `border-bottom-style` | ✅ Supported |  |
| `border-bottom-width` | ✅ Supported |  |
| `border-color` | ✅ Supported |  |
| `border-end-end-radius` | ✅ Supported |  |
| `border-end-start-radius` | ✅ Supported |  |
| `border-image` | ✅ Supported |  |
| `border-image-outset` | ✅ Supported |  |
| `border-image-repeat` | ✅ Supported |  |
| `border-image-slice` | ✅ Supported |  |
| `border-image-source` | ✅ Supported |  |
| `border-image-width` | ✅ Supported |  |
| `border-inline` | ✅ Supported |  |
| `border-inline-color` | ✅ Supported |  |
| `border-inline-end` | ✅ Supported |  |
| `border-inline-end-color` | ✅ Supported |  |
| `border-inline-end-style` | ✅ Supported |  |
| `border-inline-end-width` | ✅ Supported |  |
| `border-inline-start` | ✅ Supported |  |
| `border-inline-start-color` | ✅ Supported |  |
| `border-inline-start-style` | ✅ Supported |  |
| `border-inline-start-width` | ✅ Supported |  |
| `border-inline-style` | ✅ Supported |  |
| `border-inline-width` | ✅ Supported |  |
| `border-left` | ✅ Supported |  |
| `border-left-color` | ✅ Supported |  |
| `border-left-style` | ✅ Supported |  |
| `border-left-width` | ✅ Supported |  |
| `border-radius` | ✅ Supported |  |
| `border-right` | ✅ Supported |  |
| `border-right-color` | ✅ Supported |  |
| `border-right-style` | ✅ Supported |  |
| `border-right-width` | ✅ Supported |  |
| `border-start-end-radius` | ✅ Supported |  |
| `border-start-start-radius` | ✅ Supported |  |
| `border-style` | ✅ Supported |  |
| `border-top` | ✅ Supported |  |
| `border-top-color` | ✅ Supported |  |
| `border-top-left-radius` | ✅ Supported |  |
| `border-top-right-radius` | ✅ Supported |  |
| `border-top-style` | ✅ Supported |  |
| `border-top-width` | ✅ Supported |  |
| `border-width` | ✅ Supported |  |
| `box-decoration-break` | ✅ Supported |  |
| `box-shadow` | ✅ Supported |  |
| `corner-block-end-shape` | ❌ Not supported |  |
| `corner-block-start-shape` | ❌ Not supported |  |
| `corner-bottom-left-shape` | ❌ Not supported |  |
| `corner-bottom-right-shape` | ❌ Not supported |  |
| `corner-bottom-shape` | ❌ Not supported |  |
| `corner-end-end-shape` | ❌ Not supported |  |
| `corner-end-start-shape` | ❌ Not supported |  |
| `corner-inline-end-shape` | ❌ Not supported |  |
| `corner-inline-start-shape` | ❌ Not supported |  |
| `corner-left-shape` | ❌ Not supported |  |
| `corner-right-shape` | ❌ Not supported |  |
| `corner-shape` | ❌ Not supported |  |
| `corner-start-end-shape` | ❌ Not supported |  |
| `corner-start-start-shape` | ❌ Not supported |  |
| `corner-top-left-shape` | ❌ Not supported |  |
| `corner-top-right-shape` | ❌ Not supported |  |
| `corner-top-shape` | ❌ Not supported |  |
| `margin` | ✅ Supported |  |
| `margin-block` | ✅ Supported |  |
| `margin-block-end` | ✅ Supported |  |
| `margin-block-start` | ✅ Supported |  |
| `margin-bottom` | ✅ Supported |  |
| `margin-inline` | ✅ Supported |  |
| `margin-inline-end` | ✅ Supported |  |
| `margin-inline-start` | ✅ Supported |  |
| `margin-left` | ✅ Supported |  |
| `margin-right` | ✅ Supported |  |
| `margin-top` | ✅ Supported |  |
| `outline` | ✅ Supported |  |
| `outline-color` | ✅ Supported |  |
| `outline-offset` | ✅ Supported |  |
| `outline-style` | ✅ Supported |  |
| `outline-width` | ✅ Supported |  |
| `padding` | ✅ Supported |  |
| `padding-block` | ✅ Supported |  |
| `padding-block-end` | ✅ Supported |  |
| `padding-block-start` | ✅ Supported |  |
| `padding-bottom` | ✅ Supported |  |
| `padding-inline` | ✅ Supported |  |
| `padding-inline-end` | ✅ Supported |  |
| `padding-inline-start` | ✅ Supported |  |
| `padding-left` | ✅ Supported |  |
| `padding-right` | ✅ Supported |  |
| `padding-top` | ✅ Supported |  |

### Backgrounds

| Property | Status | |
|---|---|---|
| `background` | ✅ Supported |  |
| `background-attachment` | ✅ Supported |  |
| `background-blend-mode` | ✅ Supported |  |
| `background-clip` | ✅ Supported |  |
| `background-color` | ✅ Supported |  |
| `background-image` | ✅ Supported |  |
| `background-origin` | ✅ Supported |  |
| `background-position` | ✅ Supported |  |
| `background-position-x` | ✅ Supported |  |
| `background-position-y` | ✅ Supported |  |
| `background-repeat` | ✅ Supported |  |
| `background-size` | ✅ Supported |  |

### Colour, clipping, masks and effects

| Property | Status | |
|---|---|---|
| `accent-color` | ✅ Supported | Check boxes, radio buttons, sliders and progress bars. |
| `backdrop-filter` | ✅ Supported |  |
| `clip` | ✅ Supported |  |
| `clip-path` | ✅ Supported |  |
| `clip-rule` | ✅ Supported |  |
| `color` | ✅ Supported |  |
| `color-adjust` | ✅ Supported |  |
| `color-scheme` | ✅ Supported |  |
| `filter` | ✅ Supported |  |
| `forced-color-adjust` | ✅ Supported |  |
| `mask` | ✅ Supported |  |
| `mask-clip` | ✅ Supported |  |
| `mask-composite` | ✅ Supported |  |
| `mask-image` | ✅ Supported |  |
| `mask-mode` | ✅ Supported |  |
| `mask-origin` | ✅ Supported |  |
| `mask-position` | ✅ Supported |  |
| `mask-position-x` | ✅ Supported |  |
| `mask-position-y` | ✅ Supported |  |
| `mask-repeat` | ✅ Supported |  |
| `mask-size` | ✅ Supported |  |
| `mask-type` | ✅ Supported |  |
| `mix-blend-mode` | ✅ Supported |  |
| `opacity` | ✅ Supported |  |
| `print-color-adjust` | ⚠ Partial | Taken, with nothing to do: kweb does not print. |

### Fonts

| Property | Status | |
|---|---|---|
| `font` | ✅ Supported |  |
| `font-family` | ✅ Supported |  |
| `font-feature-settings` | ✅ Supported |  |
| `font-kerning` | ✅ Supported |  |
| `font-language-override` | ✅ Supported |  |
| `font-optical-sizing` | ✅ Supported |  |
| `font-palette` | ✅ Supported |  |
| `font-size` | ✅ Supported |  |
| `font-size-adjust` | ✅ Supported |  |
| `font-stretch` | ✅ Supported |  |
| `font-style` | ✅ Supported |  |
| `font-synthesis` | ✅ Supported |  |
| `font-synthesis-position` | ✅ Supported |  |
| `font-synthesis-small-caps` | ✅ Supported |  |
| `font-synthesis-style` | ✅ Supported |  |
| `font-synthesis-weight` | ✅ Supported |  |
| `font-variant` | ✅ Supported |  |
| `font-variant-alternates` | ✅ Supported |  |
| `font-variant-caps` | ✅ Supported |  |
| `font-variant-east-asian` | ✅ Supported |  |
| `font-variant-emoji` | ✅ Supported |  |
| `font-variant-ligatures` | ✅ Supported |  |
| `font-variant-numeric` | ✅ Supported |  |
| `font-variant-position` | ✅ Supported |  |
| `font-variation-settings` | ✅ Supported |  |
| `font-weight` | ✅ Supported |  |
| `font-width` | ✅ Supported |  |

### Text

| Property | Status | |
|---|---|---|
| `alignment-baseline` | ✅ Supported |  |
| `baseline-shift` | ✅ Supported |  |
| `baseline-source` | ✅ Supported |  |
| `direction` | ✅ Supported |  |
| `dominant-baseline` | ✅ Supported |  |
| `hyphenate-character` | ✅ Supported |  |
| `hyphenate-limit-chars` | ✅ Supported |  |
| `hyphens` | ✅ Supported |  |
| `initial-letter` | ✅ Supported |  |
| `letter-spacing` | ✅ Supported |  |
| `lighting-color` | ✅ Supported |  |
| `line-break` | ✅ Supported |  |
| `line-clamp` | ✅ Supported |  |
| `line-height` | ✅ Supported |  |
| `quotes` | ✅ Supported |  |
| `ruby-align` | ✅ Supported |  |
| `ruby-position` | ✅ Supported |  |
| `tab-size` | ✅ Supported |  |
| `text-align` | ✅ Supported |  |
| `text-align-last` | ✅ Supported |  |
| `text-anchor` | ✅ Supported |  |
| `text-autospace` | ✅ Supported |  |
| `text-box` | ✅ Supported |  |
| `text-box-edge` | ✅ Supported |  |
| `text-box-trim` | ✅ Supported |  |
| `text-combine-upright` | ❌ Not supported |  |
| `text-decoration` | ✅ Supported |  |
| `text-decoration-color` | ✅ Supported |  |
| `text-decoration-line` | ✅ Supported |  |
| `text-decoration-skip-ink` | ✅ Supported |  |
| `text-decoration-style` | ✅ Supported |  |
| `text-decoration-thickness` | ✅ Supported |  |
| `text-emphasis` | ✅ Supported |  |
| `text-emphasis-color` | ✅ Supported |  |
| `text-emphasis-position` | ✅ Supported |  |
| `text-emphasis-style` | ✅ Supported |  |
| `text-indent` | ✅ Supported |  |
| `text-justify` | ✅ Supported |  |
| `text-orientation` | ❌ Not supported |  |
| `text-overflow` | ✅ Supported |  |
| `text-rendering` | ✅ Supported |  |
| `text-shadow` | ✅ Supported |  |
| `text-size-adjust` | ✅ Supported |  |
| `text-spacing-trim` | ❌ Not supported |  |
| `text-transform` | ✅ Supported |  |
| `text-underline-offset` | ✅ Supported |  |
| `text-underline-position` | ✅ Supported |  |
| `text-wrap` | ✅ Supported |  |
| `text-wrap-mode` | ✅ Supported |  |
| `text-wrap-style` | ✅ Supported |  |
| `unicode-bidi` | ✅ Supported |  |
| `vertical-align` | ✅ Supported |  |
| `white-space` | ✅ Supported |  |
| `white-space-collapse` | ✅ Supported |  |
| `word-break` | ✅ Supported |  |
| `word-spacing` | ✅ Supported |  |
| `word-wrap` | ✅ Supported |  |
| `writing-mode` | ✅ Supported |  |

### Flexbox

| Property | Status | |
|---|---|---|
| `flex` | ✅ Supported |  |
| `flex-basis` | ✅ Supported |  |
| `flex-direction` | ✅ Supported |  |
| `flex-flow` | ✅ Supported |  |
| `flex-grow` | ✅ Supported |  |
| `flex-shrink` | ✅ Supported |  |
| `flex-wrap` | ✅ Supported |  |
| `order` | ✅ Supported |  |

### Grid

| Property | Status | |
|---|---|---|
| `grid` | ✅ Supported |  |
| `grid-area` | ✅ Supported |  |
| `grid-auto-columns` | ✅ Supported |  |
| `grid-auto-flow` | ✅ Supported |  |
| `grid-auto-rows` | ✅ Supported |  |
| `grid-column` | ✅ Supported |  |
| `grid-column-end` | ✅ Supported |  |
| `grid-column-gap` | ✅ Supported |  |
| `grid-column-start` | ✅ Supported |  |
| `grid-gap` | ✅ Supported |  |
| `grid-row` | ✅ Supported |  |
| `grid-row-end` | ✅ Supported |  |
| `grid-row-gap` | ✅ Supported |  |
| `grid-row-start` | ✅ Supported |  |
| `grid-template` | ✅ Supported |  |
| `grid-template-areas` | ✅ Supported |  |
| `grid-template-columns` | ✅ Supported |  |
| `grid-template-rows` | ✅ Supported |  |

### Box alignment

| Property | Status | |
|---|---|---|
| `align-content` | ✅ Supported |  |
| `align-items` | ✅ Supported |  |
| `align-self` | ✅ Supported |  |
| `column-gap` | ✅ Supported |  |
| `gap` | ✅ Supported |  |
| `justify-content` | ✅ Supported |  |
| `justify-items` | ✅ Supported |  |
| `justify-self` | ✅ Supported |  |
| `place-content` | ✅ Supported |  |
| `place-items` | ✅ Supported |  |
| `place-self` | ✅ Supported |  |
| `row-gap` | ✅ Supported |  |

### Multi-column layout

| Property | Status | |
|---|---|---|
| `break-after` | ⚠ Partial | Between columns. kweb does not print, so not between pages. |
| `break-before` | ⚠ Partial | Between columns. kweb does not print, so not between pages. |
| `break-inside` | ⚠ Partial | Within columns. kweb does not print, so not within pages. |
| `column-count` | ✅ Supported |  |
| `column-fill` | ✅ Supported |  |
| `column-rule` | ✅ Supported |  |
| `column-rule-color` | ✅ Supported |  |
| `column-rule-style` | ✅ Supported |  |
| `column-rule-width` | ✅ Supported |  |
| `column-span` | ✅ Supported |  |
| `column-width` | ✅ Supported |  |
| `columns` | ✅ Supported |  |
| `orphans` | ⚠ Partial | In columns only: kweb does not print. |
| `widows` | ⚠ Partial | In columns only: kweb does not print. |

### Tables

| Property | Status | |
|---|---|---|
| `border-collapse` | ✅ Supported |  |
| `border-spacing` | ✅ Supported |  |
| `caption-side` | ✅ Supported |  |
| `empty-cells` | ✅ Supported |  |
| `table-layout` | ✅ Supported |  |

### Lists and counters

| Property | Status | |
|---|---|---|
| `counter-increment` | ✅ Supported |  |
| `counter-reset` | ✅ Supported |  |
| `counter-set` | ✅ Supported |  |
| `list-style` | ✅ Supported |  |
| `list-style-image` | ✅ Supported |  |
| `list-style-position` | ✅ Supported |  |
| `list-style-type` | ✅ Supported |  |

### Transforms and motion paths

| Property | Status | |
|---|---|---|
| `backface-visibility` | ✅ Supported |  |
| `offset` | ✅ Supported |  |
| `offset-anchor` | ✅ Supported |  |
| `offset-distance` | ✅ Supported |  |
| `offset-path` | ✅ Supported |  |
| `offset-position` | ✅ Supported |  |
| `offset-rotate` | ✅ Supported |  |
| `perspective` | ✅ Supported |  |
| `perspective-origin` | ✅ Supported |  |
| `rotate` | ✅ Supported |  |
| `scale` | ✅ Supported |  |
| `transform` | ✅ Supported |  |
| `transform-box` | ✅ Supported |  |
| `transform-origin` | ✅ Supported |  |
| `transform-style` | ✅ Supported |  |
| `translate` | ✅ Supported |  |

### Transitions, animations and view transitions

| Property | Status | |
|---|---|---|
| `animation` | ✅ Supported |  |
| `animation-composition` | ✅ Supported |  |
| `animation-delay` | ✅ Supported |  |
| `animation-direction` | ✅ Supported |  |
| `animation-duration` | ✅ Supported |  |
| `animation-fill-mode` | ✅ Supported |  |
| `animation-iteration-count` | ✅ Supported |  |
| `animation-name` | ✅ Supported |  |
| `animation-play-state` | ✅ Supported |  |
| `animation-range` | ✅ Supported |  |
| `animation-range-end` | ✅ Supported |  |
| `animation-range-start` | ✅ Supported |  |
| `animation-timeline` | ✅ Supported |  |
| `animation-timing-function` | ✅ Supported |  |
| `scroll-timeline` | ✅ Supported |  |
| `scroll-timeline-axis` | ✅ Supported |  |
| `scroll-timeline-name` | ✅ Supported |  |
| `timeline-scope` | ✅ Supported |  |
| `transition` | ✅ Supported |  |
| `transition-behavior` | ✅ Supported |  |
| `transition-delay` | ✅ Supported |  |
| `transition-duration` | ✅ Supported |  |
| `transition-property` | ✅ Supported |  |
| `transition-timing-function` | ✅ Supported |  |
| `view-timeline` | ✅ Supported |  |
| `view-timeline-axis` | ✅ Supported |  |
| `view-timeline-inset` | ✅ Supported |  |
| `view-timeline-name` | ✅ Supported |  |
| `view-transition-class` | ✅ Supported |  |
| `view-transition-group` | ✅ Supported |  |
| `view-transition-name` | ✅ Supported |  |

### Scrolling

| Property | Status | |
|---|---|---|
| `overscroll-behavior` | ✅ Supported |  |
| `overscroll-behavior-block` | ✅ Supported |  |
| `overscroll-behavior-inline` | ✅ Supported |  |
| `overscroll-behavior-x` | ✅ Supported |  |
| `overscroll-behavior-y` | ✅ Supported |  |
| `scroll-behavior` | ✅ Supported |  |
| `scroll-initial-target` | ✅ Supported |  |
| `scroll-margin` | ✅ Supported |  |
| `scroll-margin-block` | ✅ Supported |  |
| `scroll-margin-block-end` | ✅ Supported |  |
| `scroll-margin-block-start` | ✅ Supported |  |
| `scroll-margin-bottom` | ✅ Supported |  |
| `scroll-margin-inline` | ✅ Supported |  |
| `scroll-margin-inline-end` | ✅ Supported |  |
| `scroll-margin-inline-start` | ✅ Supported |  |
| `scroll-margin-left` | ✅ Supported |  |
| `scroll-margin-right` | ✅ Supported |  |
| `scroll-margin-top` | ✅ Supported |  |
| `scroll-marker-group` | ✅ Supported |  |
| `scroll-padding` | ✅ Supported |  |
| `scroll-padding-block` | ✅ Supported |  |
| `scroll-padding-block-end` | ✅ Supported |  |
| `scroll-padding-block-start` | ✅ Supported |  |
| `scroll-padding-bottom` | ✅ Supported |  |
| `scroll-padding-inline` | ✅ Supported |  |
| `scroll-padding-inline-end` | ✅ Supported |  |
| `scroll-padding-inline-start` | ✅ Supported |  |
| `scroll-padding-left` | ✅ Supported |  |
| `scroll-padding-right` | ✅ Supported |  |
| `scroll-padding-top` | ✅ Supported |  |
| `scroll-snap-align` | ✅ Supported |  |
| `scroll-snap-stop` | ✅ Supported |  |
| `scroll-snap-type` | ✅ Supported |  |
| `scroll-target-group` | ✅ Supported |  |
| `scrollbar-color` | ✅ Supported |  |
| `scrollbar-gutter` | ✅ Supported |  |
| `scrollbar-width` | ✅ Supported |  |

### Anchor positioning

| Property | Status | |
|---|---|---|
| `anchor-name` | ✅ Supported |  |
| `anchor-scope` | ✅ Supported |  |
| `position-anchor` | ✅ Supported |  |
| `position-area` | ✅ Supported |  |
| `position-try` | ✅ Supported |  |
| `position-try-fallbacks` | ✅ Supported |  |
| `position-try-order` | ✅ Supported |  |
| `position-visibility` | ✅ Supported |  |

### Interaction

| Property | Status | |
|---|---|---|
| `appearance` | ✅ Supported | `none` leaves a control to the page; `auto` draws it as the desktop does (Kite's style sheet for controls). |
| `caret-animation` | ✅ Supported |  |
| `caret-color` | ✅ Supported |  |
| `cursor` | ✅ Supported |  |
| `interactivity` | ✅ Supported |  |
| `pointer-events` | ✅ Supported |  |
| `touch-action` | ⚠ Partial | See docs/kweb.md (touch input). |
| `user-select` | ✅ Supported |  |
| `will-change` | ✅ Supported |  |

### Shapes and images

| Property | Status | |
|---|---|---|
| `image-orientation` | ✅ Supported |  |
| `image-rendering` | ✅ Supported |  |
| `object-fit` | ✅ Supported |  |
| `object-position` | ✅ Supported |  |
| `object-view-box` | ✅ Supported |  |
| `shape-image-threshold` | ✅ Supported |  |
| `shape-margin` | ✅ Supported |  |
| `shape-outside` | ✅ Supported |  |
| `shape-rendering` | ✅ Supported |  |

### SVG

| Property | Status | |
|---|---|---|
| `buffered-rendering` | ❌ Not supported |  |
| `color-interpolation` | ✅ Supported |  |
| `color-interpolation-filters` | ✅ Supported |  |
| `color-rendering` | ✅ Supported |  |
| `cx` | ✅ Supported |  |
| `cy` | ✅ Supported |  |
| `d` | ✅ Supported |  |
| `fill` | ✅ Supported |  |
| `fill-opacity` | ✅ Supported |  |
| `fill-rule` | ✅ Supported |  |
| `flood-color` | ✅ Supported |  |
| `flood-opacity` | ✅ Supported |  |
| `marker` | ✅ Supported |  |
| `marker-end` | ✅ Supported |  |
| `marker-mid` | ✅ Supported |  |
| `marker-start` | ✅ Supported |  |
| `paint-order` | ✅ Supported |  |
| `r` | ✅ Supported |  |
| `rx` | ✅ Supported |  |
| `ry` | ✅ Supported |  |
| `stop-color` | ✅ Supported |  |
| `stop-opacity` | ✅ Supported |  |
| `stroke` | ✅ Supported |  |
| `stroke-dasharray` | ✅ Supported |  |
| `stroke-dashoffset` | ✅ Supported |  |
| `stroke-linecap` | ✅ Supported |  |
| `stroke-linejoin` | ✅ Supported |  |
| `stroke-miterlimit` | ✅ Supported |  |
| `stroke-opacity` | ✅ Supported |  |
| `stroke-width` | ✅ Supported |  |
| `vector-effect` | ✅ Supported |  |
| `x` | ✅ Supported |  |
| `y` | ✅ Supported |  |

### Printing

| Property | Status | |
|---|---|---|
| `page` | ⚠ Partial | Taken, with nothing to do: kweb does not print. |
| `page-break-after` | ⚠ Partial | As `break-after`. |
| `page-break-before` | ⚠ Partial | As `break-before`. |
| `page-break-inside` | ⚠ Partial | As `break-inside`. |

### Other

| Property | Status | |
|---|---|---|
| `all` | ✅ Supported |  |
| `app-region` | ❌ Not supported |  |
| `content` | ✅ Supported |  |
| `dynamic-range-limit` | ✅ Supported |  |
| `math-depth` | ✅ Supported |  |
| `math-shift` | ✅ Supported |  |
| `math-style` | ✅ Supported |  |
| `overlay` | ❌ Not supported |  |
| `reading-flow` | ✅ Supported |  |
| `reading-order` | ✅ Supported |  |
| `speak` | ❌ Not supported |  |

### Prefixed names

kweb takes 61 names with a prefix (`-webkit-`, `-moz-`) for properties above, among them
`-webkit-appearance`, `-webkit-line-clamp`, `-webkit-mask` and its longhands, `-webkit-text-size-adjust`,
`-webkit-text-security` and the old names of flexbox, transforms, transitions and animations.

Not taken, of the 90 more that Chromium has:

`-webkit-app-region`, `-webkit-border-after`, `-webkit-border-after-color`, `-webkit-border-after-style`, `-webkit-border-after-width`, `-webkit-border-before`, `-webkit-border-before-color`, `-webkit-border-before-style`, `-webkit-border-before-width`, `-webkit-border-end`, `-webkit-border-end-color`, `-webkit-border-end-style`, `-webkit-border-end-width`, `-webkit-border-horizontal-spacing`, `-webkit-border-start`, `-webkit-border-start-color`, `-webkit-border-start-style`, `-webkit-border-start-width`, `-webkit-border-vertical-spacing`, `-webkit-box-align`, `-webkit-box-decoration-break`, `-webkit-box-direction`, `-webkit-box-flex`, `-webkit-box-ordinal-group`, `-webkit-box-orient`, `-webkit-box-pack`, `-webkit-box-reflect`, `-webkit-column-break-after`, `-webkit-column-break-before`, `-webkit-column-break-inside`, `-webkit-column-count`, `-webkit-column-gap`, `-webkit-column-rule`, `-webkit-column-rule-color`, `-webkit-column-rule-style`, `-webkit-column-rule-width`, `-webkit-column-span`, `-webkit-column-width`, `-webkit-columns`, `-webkit-font-smoothing`, `-webkit-hyphenate-character`, `-webkit-line-break`, `-webkit-locale`, `-webkit-logical-height`, `-webkit-logical-width`, `-webkit-margin-after`, `-webkit-margin-before`, `-webkit-margin-end`, `-webkit-margin-start`, `-webkit-mask-box-image`, `-webkit-mask-box-image-outset`, `-webkit-mask-box-image-repeat`, `-webkit-mask-box-image-slice`, `-webkit-mask-box-image-source`, `-webkit-mask-box-image-width`, `-webkit-max-logical-height`, `-webkit-max-logical-width`, `-webkit-min-logical-height`, `-webkit-min-logical-width`, `-webkit-opacity`, `-webkit-padding-after`, `-webkit-padding-before`, `-webkit-padding-end`, `-webkit-padding-start`, `-webkit-perspective-origin-x`, `-webkit-perspective-origin-y`, `-webkit-print-color-adjust`, `-webkit-rtl-ordering`, `-webkit-ruby-position`, `-webkit-shape-image-threshold`, `-webkit-shape-margin`, `-webkit-shape-outside`, `-webkit-tap-highlight-color`, `-webkit-text-combine`, `-webkit-text-decorations-in-effect`, `-webkit-text-emphasis`, `-webkit-text-emphasis-color`, `-webkit-text-emphasis-position`, `-webkit-text-emphasis-style`, `-webkit-text-fill-color`, `-webkit-text-orientation`, `-webkit-text-stroke`, `-webkit-text-stroke-color`, `-webkit-text-stroke-width`, `-webkit-transform-origin-x`, `-webkit-transform-origin-y`, `-webkit-transform-origin-z`, `-webkit-user-drag`, `-webkit-user-modify`, `-webkit-writing-mode`.
