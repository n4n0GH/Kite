.pragma library
// Readable colours for text and monochrome icons on what the style paints under
// them: list rows (the chosen row in the selection colour, a hovered one in a
// tint of it: Hello and Breeze lay the selection colour over the row, 30 % and
// 20 % opaque) and pressed tool buttons (KiteToolButton.qml). A scheme with a
// dark selection colour makes dark text, icons and the link colour (often the
// selection colour itself) unreadable there. Colours are QML colors or
// {r, g, b, a} with parts from 0 to 1. Tested with node: rowink.test.js.

// How strong the style's hover tint is assumed to be (Hello's; Breeze's is lighter).
const HOVER_TINT = 0.3
// WCAG's contrast for ordinary text, and for graphics such as icons.
const ENOUGH = 4.5
const ENOUGH_GRAPHICS = 3

function luminance(c) {
    const lin = (v) => v <= 0.03928 ? v / 12.92 : Math.pow((v + 0.055) / 1.055, 2.4)
    return 0.2126 * lin(c.r) + 0.7152 * lin(c.g) + 0.0722 * lin(c.b)
}

function contrast(a, b) {
    const x = luminance(a), y = luminance(b)
    return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05)
}

// `over` laid on `base`, `alpha` opaque.
function mix(base, over, alpha) {
    return {r: base.r + (over.r - base.r) * alpha, g: base.g + (over.g - base.g) * alpha, b: base.b + (over.b - base.b) * alpha, a: 1}
}

// What the row shows under its text.
function under(background, highlight, chosen, hovered) {
    if (chosen) return highlight
    if (hovered) return mix(background, highlight, HOVER_TINT * (highlight.a === undefined ? 1 : highlight.a))
    return background
}

// The first of `wanted` and then `others` that reads on `background` (contrast
// `enough`, 4.5 if not given); if none does, the one that reads best.
function ink(wanted, background, others, enough) {
    const all = [wanted].concat(others || [])
    for (const c of all) if (contrast(c, background) >= (enough || ENOUGH)) return c
    let best = all[0]
    for (const c of all) if (contrast(c, background) > contrast(best, background)) best = c
    return best
}

// The colour for a row's text or icons. `theme` holds the colour scheme's
// textColor, highlightedTextColor, backgroundColor and highlightColor (a
// Kirigami.Theme); `wanted` is the colour the row uses otherwise (the text
// colour, the link colour...). A chosen row takes the scheme's text colour for
// selections, as KDE's own list items do; a hovered one keeps `wanted` if it
// reads on the tint, else the text colour or the one for selections. Other rows
// are left as they are.
function rowInk(theme, wanted, chosen, hovered) {
    if (chosen) return theme.highlightedTextColor
    if (!hovered) return wanted
    return ink(wanted, under(theme.backgroundColor, theme.highlightColor, false, true), [theme.textColor, theme.highlightedTextColor])
}

// The colour for a tool button's monochrome icon while it's pressed, on `fill`,
// what the style paints there (DesktopStyle.pressedToolButton): `wanted` (the
// icon's colour otherwise) if it reads on it, else the text colour or the one
// for selections. Hello fills a pressed button with the selection colour, so
// its icons turn to the colour for selections, as Hello's own buttons' do;
// Breeze's light tint keeps them as they are.
function pressedInk(theme, wanted, fill) {
    return ink(wanted, fill, [theme.textColor, theme.highlightedTextColor], ENOUGH_GRAPHICS)
}
