.pragma library
// The addresses in an element's attributes, for the tree of kweb's developer tools
// (KwebDevElements.qml): which parts of a value lead somewhere, and which of those may be a
// picture, that a small one of is shown when the pointer rests on it. Those are fetched for it;
// the others never are, only opened when asked for.

const pictureAttributes = ["src", "poster", "lowsrc", "background", "data-src", "data-original", "data-lazy-src", "data-bg", "data-background", "xlink:href"]
const pictureSetAttributes = ["srcset", "data-srcset", "imagesrcset"]
// Elements whose `src` is something else than a picture.
const noPictures = ["script", "iframe", "frame", "embed", "video", "audio", "source", "track"]
// Attributes that hold an address on these elements only.
const addressOn = {
    action: ["form"], formaction: ["button", "input"], data: ["object"], longdesc: ["img", "frame", "iframe"],
    cite: ["blockquote", "q", "ins", "del"], manifest: ["html"]
}

function pictureLike(v) { return /^data:image\//i.test(v) || /\.(png|jpe?g|gif|webp|avif|svg|ico|bmp|jxl|apng|tiff?)([?#]|$)/i.test(v) }

// The value in parts, in order and whole: {text}, or {text, link: "picture" | "address"}.
// attrs: all of the element's, [[name, value], …].
function parts(element, attribute, value, attrs) {
    const name = attribute.toLowerCase(), v = value.trim(), out = []
    const add = (text, link) => { if (text !== "") out.push(link ? {text: text, link: link} : {text: text}) }
    let at = 0
    const linked = (start, address) => {
        add(value.slice(at, start))
        add(address, "picture")
        at = start + address.length
    }
    if (pictureSetAttributes.includes(name)) {
        // Each candidate's address, not its width or density. (An address may have commas in
        // it, but not at its end.)
        const re = /[\s,]*([^\s,]\S*)[^,]*/g
        let m
        while ((m = re.exec(value)) !== null) {
            const address = m[1].replace(/,+$/, "")
            linked(m.index + m[0].indexOf(m[1]), address)
            if (address !== m[1]) re.lastIndex = at
        }
        add(value.slice(at))
        return out
    }
    if (name === "style") {
        const re = /url\(\s*(['"]?)([^'")]+)\1\s*\)/g
        let m
        while ((m = re.exec(value)) !== null) linked(m.index + m[0].indexOf(m[2]), m[2])
        add(value.slice(at))
        return out
    }
    add(value, linkOf(element, name, v, attrs))
    return out
}

function linkOf(element, name, v, attrs) {
    // (A name space is no address, whatever it looks like; nor is a script.)
    if (v === "" || /^xmlns(:|$)/.test(name) || /^javascript:/i.test(v)) return ""
    const icon = element === "link" && attrs.some(a => a[0].toLowerCase() === "rel" && /icon|image/i.test(a[1]))
    // (What is in the same page, as the pictures of an SVG's `use` often are, is nowhere to go;
    // but a link is a link.)
    const within = v.startsWith("#") && element !== "a" && element !== "area"
    if (within) return ""
    if ((pictureAttributes.includes(name) && !(name === "src" && noPictures.includes(element))) || (name === "href" && icon) || pictureLike(v)) return "picture"
    if (name === "href" || name === "src" || (addressOn[name] || []).includes(element) || /^https?:\/\/[^\s\/]+\S*$/i.test(v)) return "address"
    return ""
}
