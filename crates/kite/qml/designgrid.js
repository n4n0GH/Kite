.pragma library
// The layout grids and rulers that kweb's developer tools draw over a page
// (KwebDevGuides.qml): where a grid's columns are for a page of a width, and the steps
// of a ruler. All lengths are the page's CSS pixels. Tested with node:
// designgrid.test.js. (Qt's JavaScript has no String.trimEnd, trimStart, replaceAll or at.)

// The column grids to choose from, in the order of the menu.
var PRESETS = [
    {id: "bootstrap", title: "Bootstrap (12 columns)"},
    {id: "material", title: "Material Design (4 · 8 · 12 columns)"},
    {id: "960-12", title: "960 Grid (12 columns)"},
    {id: "960-16", title: "960 Grid (16 columns)"},
    {id: "tailwind", title: "Tailwind container (12 columns)"},
    {id: "tailwind-7xl", title: "Tailwind max-w-7xl (12 columns)"},
    {id: "custom", title: "Custom"},
]

// A custom grid from its setting, "columns gutter margin maxWidth" (0: as wide as the
// page lets it be), kept within what can be drawn.
function custom(text) {
    const n = String(text || "").split(/[\s,]+/).map(Number)
    const num = (v, least, most, otherwise) => isFinite(v) ? Math.max(least, Math.min(most, Math.round(v))) : otherwise
    return {columns: num(n[0], 1, 48, 12), gutter: num(n[1], 0, 400, 24), margin: num(n[2], 0, 2000, 24), max: num(n[3], 0, 10000, 0)}
}

// Columns of one width between `left` and `right`, `gutter` apart.
function spread(count, gutter, left, right, label) {
    const width = (right - left - (count - 1) * gutter) / count
    if (!(width > 0)) return null
    return {count: count, gutter: gutter, left: left, width: width, body: right - left, label: label}
}

// Where a grid's columns are in a page `w` wide: {count, gutter, left: the first
// column's left edge, width: a column's, body: from the first column's left edge to
// the last one's right, label: what it is, for the overlay}. null for no grid, or
// where the page is too narrow for it.
//
// - Bootstrap 5: 12 columns in a container that is centred and as wide as the
//   breakpoint says (540, 720, 960, 1140, 1320; the page's width under 576), with a
//   gutter of 24 (half of it inside the container's edges).
// - Material Design (its responsive layout grid): 4 columns with margins and gutters
//   of 16 under 600; 8 columns, margins 32, gutters 24 under 905; 12 columns in a body
//   of 840 under 1240; 12 columns with margins of 200 under 1440; 12 columns in a body
//   of 1040 from there.
// - 960 Grid System: a container of 960, centred, with 12 columns of 60 or 16 of 40,
//   10 of margin at each side of a column (gutters of 20).
// - Tailwind CSS has no grid of its own; these are its two usual frames for
//   `grid grid-cols-12`, centred as `mx-auto` puts them:
//   `container`: as wide as the largest breakpoint the page is as wide as (sm 640, md 768,
//   lg 1024, xl 1280, 2xl 1536; the page's width under 640), no padding, `gap-4` (16);
//   `max-w-7xl px-4 sm:px-6 lg:px-8` (Tailwind UI's page frame): at most 1280, padding
//   of 16, 24 from sm, 32 from lg, `gap-8` (32).
function columns(preset, w, customText) {
    if (!(w > 0)) return null
    if (preset === "bootstrap") {
        const c = w >= 1400 ? 1320 : w >= 1200 ? 1140 : w >= 992 ? 960 : w >= 768 ? 720 : w >= 576 ? 540 : w
        const left = (w - c) / 2
        return spread(12, 24, left + 12, left + c - 12, "Bootstrap · container " + Math.round(c))
    }
    if (preset === "material") {
        if (w < 600) return spread(4, 16, 16, w - 16, "Material · margins 16")
        if (w < 905) return spread(8, 24, 32, w - 32, "Material · margins 32")
        if (w < 1240) return spread(12, 24, (w - 840) / 2, (w + 840) / 2, "Material · body 840")
        if (w < 1440) return spread(12, 24, 200, w - 200, "Material · margins 200")
        return spread(12, 24, (w - 1040) / 2, (w + 1040) / 2, "Material · body 1040")
    }
    if (preset === "960-12" || preset === "960-16") {
        const left = Math.max(0, (w - 960) / 2)
        return spread(preset === "960-12" ? 12 : 16, 20, left + 10, left + 950, "960 Grid")
    }
    if (preset === "tailwind") {
        const steps = [["2xl", 1536], ["xl", 1280], ["lg", 1024], ["md", 768], ["sm", 640]]
        const at = steps.find(s => w >= s[1])
        const c = at ? at[1] : w
        const left = (w - c) / 2
        return spread(12, 16, left, left + c, "Tailwind" + (at ? " · " + at[0] : "") + " · container " + Math.round(c))
    }
    if (preset === "tailwind-7xl") {
        const pad = w >= 1024 ? 32 : w >= 640 ? 24 : 16
        const outer = Math.min(w, 1280)
        const left = (w - outer) / 2
        return spread(12, 32, left + pad, left + outer - pad, "Tailwind · max-w-7xl · px-" + pad / 4)
    }
    if (preset === "custom") {
        const c = custom(customText)
        const room = w - 2 * c.margin
        const body = c.max > 0 ? Math.min(c.max, room) : room
        return spread(c.columns, c.gutter, (w - body) / 2, (w + body) / 2, "Custom" + (c.max > 0 && body === c.max ? " · body " + c.max : " · margins " + Math.round((w - body) / 2)))
    }
    return null
}

// What the overlay says of a column grid.
function describe(g) {
    if (!g) return ""
    const r = v => String(Math.round(v * 100) / 100)
    return g.label + " · " + g.count + " × " + r(g.width) + " · gutter " + r(g.gutter)
}

// A ruler's steps at a zoom: {label: from one number to the next, tick: from one
// short line to the next}, so that numbers are at least 60 device-independent pixels
// apart and lines at least 4.
function rulerSteps(zoom) {
    const z = zoom > 0 ? zoom : 1
    let label = 1000
    for (const s of [10, 20, 50, 100, 200, 500, 1000]) if (s * z >= 60) { label = s; break }
    let tick = label
    for (const d of [10, 5, 2]) if (label / d * z >= 4) { tick = label / d; break }
    return {label: label, tick: tick}
}

// How many lines of a square grid of `size` make a stronger one (at every 80 or 100
// pixels, as design tools have it; 500 for a grid of 100).
function majorEvery(size) {
    if (size >= 100) return 5
    for (const whole of [100, 80, 120, 60]) if (whole % size === 0 && whole / size >= 2) return whole / size
    return 5
}

// Where a guide being dragged comes to rest: on a whole pixel, or on a line of what is
// drawn when one is within `reach` (of the page's pixels): the square grid's and the
// baseline rows' lines, and for an upright guide the columns' sides. `upright`: a
// guide at an x; else one at a y.
function snap(value, upright, reach, square, baseline, grid) {
    const near = []
    if (square > 0) near.push(Math.round(value / square) * square)
    if (!upright && baseline > 0) near.push(Math.round(value / baseline) * baseline)
    if (upright && grid) {
        for (let i = 0; i < grid.count; i++) {
            const x = grid.left + i * (grid.width + grid.gutter)
            near.push(x, x + grid.width)
        }
    }
    let best = Math.round(value), far = reach
    for (const n of near) {
        const d = Math.abs(n - value)
        if (d <= far) { far = d; best = Math.round(n * 100) / 100 }
    }
    return best
}

// A list of guides with one added, moved (`from` >= 0: its place in the list) or
// taken out (`value` null); in order, none twice.
function withGuide(list, from, value) {
    const out = list.filter((_, i) => i !== from)
    if (value !== null && out.indexOf(value) < 0) out.push(value)
    return out.sort((a, b) => a - b)
}
