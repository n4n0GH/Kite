# kweb's changes to Servo

kweb is built on Servo's published crates. Where Servo itself has to change, the change
lives here as a patch against the published crate, one `.patch` file for each crate.
Most of these are fixes Servo should have too. They cannot be sent there as they are:
Servo takes no contribution written by a language model (its "AI Usage Policy",
book.servo.org/policy/ai-usage.html, read 2026-12-01), and these were written by one.
What can go upstream is the fault itself: a report in a person's own words, with a small
test page, for Servo to fix its own way. The script worlds are no fix at all: they are
what an embedder needs and Servo has no interface for, done the short way (see "Script
worlds" below).

Cargo takes the patched crates from `third_party/servo` (see `[patch.crates-io]` in the
workspace's `Cargo.toml`). That folder is not in git:

```sh
crates/kweb/servo-patches/prepare.sh          # make third_party/servo; needed before the first build
crates/kweb/servo-patches/update-patches.sh   # after changing code in third_party/servo: rewrite the patches
```

`prepare.sh` takes each crate from Cargo's download cache or from crates.io, checks it
against the checksum in `crates.txt`, unpacks it and applies its patch. Without
`third_party/servo` Cargo cannot resolve the workspace at all, with or without kweb.

When Servo is updated: change the versions and checksums in `crates.txt` (the
checksums are in `Cargo.lock` before the crates are patched), run `prepare.sh`, and
mend the patches that no longer apply. A fix that has landed upstream goes from here.

## What is changed

Most of it came from working through the [Acid3](http://acid3.acidtests.org/) test,
which Servo 0.8.0 scores 83 on and kweb 100 (96 by today's standards, see "The four
older rules" below). The number is Acid3's subtest. Three more came from what pages
looked like: icons drawn with CSS masks, visited links, and shapes cut out with
`clip-path: polygon()`.

| What was wrong | The fix | Where |
|---|---|---|
| `mask-image` was not there: an element with a colour and a picture as its mask, which is how sites draw icons, was a block of that colour | The mask properties are switched on, and the case of a plain colour with pictures as mask is painted, see below | `servo-layout`: `display_list/mod.rs`, `background.rs`; the switch is set by kweb (`crates/kweb/src/engine.rs`) |
| `clip-path: polygon()` clipped nothing: a pointer made of a turned square with half of it cut away (Wikipedia's popovers) showed the whole square | Convex polygons clip, see below | `servo-layout`: `display_list/stacking_context.rs`, `clip.rs` |
| A line in a font of size zero (`font: 0/0`, used to keep fonts out of a layout) was a third of a pixel off: the font libraries hand out a font of about a pixel when asked for one of no size, and its ascent and descent moved the line | A font of size zero has no extent | `servo-layout`: `flow/inline/mod.rs` (`InlineContainerState::new`) |
| `:visited` never matched, and nothing recorded what was visited | Visited links are painted with their `:visited` colours, without pages being able to tell, see below | `servo-script`: `dom/html/links/visited.rs` (new), `layout_dom/servo_dangerous_style_element.rs`, `event_loop/script_thread.rs`, the `a` and `area` elements, `lib.rs`; `servo-layout`: `layout_impl.rs`, `display_list/mod.rs`, `paint_traversal.rs` |

And two that have nothing to do with how a page looks:

| What was wrong | The fix | Where |
|---|---|---|
| A response with more than 16 KB of HTTP headers over HTTP/2 was refused whole ("client error (SendRequest)"); YouTube's pages come with 20 KB | The HTTP/2 client takes up to 256 KB | `servo-net`: `connector.rs` |
| `Range.getClientRects()` and `getBoundingClientRect()` knew nothing of text: for a range within one text node they gave the boxes of every element after it, to the end of the document. An editor that measures a character this way (CodeMirror, in Speedometer's editor test) got a width of zero and failed | The rectangles of the selected text, each cut down to the selected part of its line, and the boxes of the outermost elements the range holds whole. Layout answers a new query for where a text node's characters are; not for right-to-left or vertical text, as the code that paints a selection | `servo-layout-api`: `lib.rs` (`Layout::query_text_rects`); `servo-layout`: `query.rs` (`process_text_rects_request`), `layout_impl.rs`; `servo-script`: `dom/range/range.rs`, `dom/window/window.rs` |
| `:has()` and `:nth-child(… of …)` were not known (the style engine has them behind switches Servo never sets), and neither was any `::-webkit-…` pseudo-element. A rule with a selector that is not known is dropped whole, with all its other selectors: YouTube's rule for the space between suggested videos names 26 kinds of element, one of them with `:not(:has(…))`, and its videos sat on top of one another | The two switches are set by kweb (`crates/kweb/src/engine.rs`). An unknown `::-webkit-…` pseudo-element is valid and matches nothing, as the Compatibility standard has it. What a `:has()` hangs on is matched anew when the page changes below it (children, attributes, states), by the marks matching leaves on such elements: the element alone where it is what the selector styles, with all in it where the selector goes on (`a:has(b) c`) | `stylo`: `servo/selector_parser.rs` (`PseudoElement::UnknownWebkit`); `servo-script`: `dom/element/element.rs` (`relative_selectors_changed`, and where it is called from: `children_changed`, `set_state`), `dom/document/document.rs` (`element_attr_will_change`) |
| A playing media element's player was paused whenever the element's state was looked at again: on `play()` while playing, and on a change of ready state. The element went on saying it plays. YouTube stood still after a seek | The player is paused only when the element is no longer "potentially playing" | `servo-script`: `dom/html/embedded_content/htmlmediaelement.rs` (`update_media_state`) |
| A media element without text tracks never fired `timeupdate` while it played (the step came after two returns for such elements). A page that goes by the event took a playing video to have stalled: YouTube showed its "buffering" wheel over it | The step is done first | `servo-script`: the same file (`time_marches_on`) |
| A page's volume and mute were handed to the sound server as the loudness of the player's stream there. That is the user's to set, in the system's mixer, and the sound server remembers it by the stream's name (GStreamer's is "Playback Stream" for every program) and gives it to the next stream of that name. A page that had played muted left every later page without sound, in every program that plays through GStreamer | The player does a page's volume and mute itself, with a volume element of its own before the sink, and leaves the stream at the sound server alone | `servo-media-gstreamer`: `player.rs` (`setup`, `set_mute`, `set_volume`) |
| The playback position was reported twice a second | Ten times a second | `servo-media-gstreamer`: `player.rs` |
| No Media Source Extensions: a page could not hand a `<video>` its media piece by piece, which is how the large video sites play anything | `MediaSource`, `SourceBuffer`, `SourceBufferList`, `URL.createObjectURL` and `srcObject` with a media source, a media element that plays one, and a player that takes one. The work under them is `crates/kweb-mse`; `docs/kweb.md`, "Sound and video", has the whole | `servo-script`: `dom/media/mediasource.rs`, `sourcebuffer.rs`, `sourcebufferlist.rs` (new), `dom/html/embedded_content/htmlmediaelement.rs`, `dom/url/url.rs`, `dom/window/window.rs`; bindings: three new `.webidl` files, `HTMLMediaElement.webidl`, `URL.webidl`, `codegen/Bindings.conf`; `servo-media-player`: `lib.rs` (`StreamType::MediaSource`, the `source_` methods of `Player`, three events); `servo-media-gstreamer`: `player.rs`, `lib.rs`, `Cargo.toml` |
| `text-overflow: ellipsis`, `-webkit-line-clamp` and `line-clamp` were not known (the style engine has the first and the last behind switches, Servo's layout did nothing with either): a title cut to two lines ran on for as many as it had, a line that was too long was cut off mid-letter | A line that is cut short ends with "…": the line's content is cut to what fits beside the ellipsis (between characters; the cut word is shaped anew), and with `line-clamp` the lines after the last that is let through are not laid out. For the lines right in the block that has the property; text that runs right to left is not handled apart | `servo-layout`: `flow/inline/line.rs` (`end_line_with_ellipsis`), `flow/inline/mod.rs` (`finish_current_line_and_reset`); `stylo`: `properties/shorthands.toml` (`-webkit-line-clamp` for Servo); switches in kweb's `engine.rs` |
| Container queries did not work: `@container` was not read at all (left to Gecko), the `container` shorthand and the `cqw` units neither, and the style engine's question "how large is this container" was a `todo!()` | They work, sizes, names and units. The layout notes the size of every container's content box after it has laid out (`layout_api::container_sizes`) and says which changed; script has what is inside those styled again and lays out once more before anything is drawn or measured. At most four such rounds in a row, for a container whose size goes by what is in it | `stylo`: `stylesheets/rule_parser.rs`, `values/specified/length.rs`, `properties/shorthands.toml`, `shorthands.rs`; `servo-layout-api`: `lib.rs`; `servo-layout`: `layout_impl.rs` (`update_container_sizes`); `servo-script`: `layout_dom/servo_dangerous_style_element.rs` (`query_container_size`), `dom/window/window.rs` (`reflow`) |
| `@container`, `@scope` and `@starting-style` rules had no objects for scripts: a script that went through a style sheet's rules with one in it ended the page's script thread (`unimplemented!()`) | `CSSContainerRule`, `CSSScopeRule`, `CSSStartingStyleRule` | `servo-script`: `dom/css/csscontainerrule.rs`, `cssscoperule.rs`, `cssstartingstylerule.rs`, `cssrule.rs`, `cssgroupingrule.rs`, `cssconditionrule.rs`; bindings: the three `.webidl` files |
| `@starting-style` did nothing: an element that appears (first styled, or no longer `display: none`) had no style to make a transition from | It goes from the style the rule gives | `stylo`: `matching.rs` (`process_animations_for_style`); with `@scope`, a switch in kweb's `engine.rs` |
| `:dir()` was not known, nor the old spellings `:-webkit-any-link` and `:-webkit-autofill`; `:in-range` was matched but could not be written. Each took its whole rule with it | Known. `:dir()` goes by the nearest `dir` attribute that names a direction (`dir=auto` counts as naming none) and is not matched anew when such an attribute changes | `stylo`: `servo/selector_parser.rs`; `servo-script`: `layout_dom/servo_dangerous_style_element.rs` |
| `:required`, `:optional`, `:in-range`, `:out-of-range` and `:default` never matched anything: the style engine matches them by states of an element that Servo never set | The states are set whenever a form control's validity is worked out (its value or an attribute changed), by the HTML standard's definitions. `:default` for a box that starts out ticked only, not for a form's default button or `<option selected>` | `servo-script`: `dom/form/validitystate.rs` (`update_form_pseudo_classes`) |
| `console.log` and its like wrote an object out ten levels deep and fifteen entries wide at each, with no limit on the whole: a tree of objects with links back to their parents came to more than a gigabyte of text and ten seconds for one message. A page that logs such objects (Vue's development warnings pass component trees; browserscore.dev has thousands) never got anywhere, and the browser that was handed each message stood still | At most 200 objects and properties are written for one value | `servo-script`: `dom/console.rs` (`MAX_LOG_ENTRIES`) |
| The width a flex container asks for was worked out by the flexbox standard's "ideal algorithm", of which the standard says that it is not Web-compatible. By it a row with one item that cannot shrink keeps every other item at its full width, so a title that could wrap counted as one long line: on browserscore.dev the main column grew to 1,294 px in a 960 px row and pushed the sidebar out of the window | The standard's other, "Web-compatible intrinsic sizing algorithm", which is what Chrome and Firefox do: the sums of the items' contributions (an implementation conforms with either) | `servo-layout`: `flexbox/layout.rs` (`main_content_sizes`) |
| An `<svg>` in a page was drawn without the page's CSS: Servo hands it to its SVG renderer as text, and only what was written as attributes was drawn. Anything coloured by a rule (`svg { fill: currentColor }`, a class, a custom property, `oklch()`) was black, and what a rule hides was shown: GitHub's logo and folder icons, browserscore.dev's score rings | The computed fill, stroke and stroke properties, opacity, `display: none`, visibility and font of every element in the `<svg>` are written into the copy it is drawn from, colours as sRGB. The copy is made anew when the style of the `<svg>` or of something in it changes (the style engine notes it, `style::servo::restyled_svg`). Servo's own rule `svg > * { display: none }` is gone: nothing in an `<svg>` gets a box either way, and with it `display` could not be told and nothing below an `<svg>`'s children was styled. Not carried: CSS `transform` on what is in an `<svg>`, gradients' `stop-color`, paints that are a `url()` (as the markup has them) | `servo-script`: `dom/svg/svgsvgelement.rs` (`write_styles_into_copy`), `dom/window/window.rs`; `stylo`: `servo/restyled_svg.rs`, `matching.rs`; `servo-layout`: `layout_impl.rs`, `query.rs` (`process_element_styles_query`), `stylesheets/servo.css`; `servo-layout-api`: `lib.rs` (`query_element_styles`) |
| `zoom` (behind a switch) left a picture at its own size while everything else of the element grew | The picture's own size grows too | `servo-layout`: `replaced.rs` |
| Every item of every numbered list had the number 0: Servo has no counters | List items are numbered as the HTML standard has it (their "ordinal value"): from the list's `start`, down in a `reversed` list, on from an item's `value`, items that are not shown left out; written in the list's style (decimal, with a leading zero, Latin and Greek letters, Roman numerals, the scripts with ten digits, `symbols()`). The number is worked out when an item's marker is made, and script has the items after a change made anew. For the items that are children of their list; `counter()`, `counter-reset` and `counter-increment` are still not there | `servo-layout`: `lists.rs` (`list_item_ordinal`, `counter_representation`); `servo-script`: `dom/element/element.rs` (`list_numbers_changed`) |
| 68 properties the HTML standard has elements reflect from their attributes did not exist, most of them the older ones scripts of older pages set (`cell.align`, `table.border`, `ol.start`): they were in Servo's interface files, commented out | They reflect: on `<ol>` (`start`, `reversed`, `type`, `compact`), table cells, rows, sections, columns, captions and tables (`align`, `ch`, `chOff`, `vAlign`, `headers`, `scope`, `abbr`, `axis`, `noWrap`, `border`, `frame`, `rules`, `summary`), `<body>`, `<li>`, `<br>`, `<dl>`, headings, `<legend>`, `<area>`, `<embed>`, `<object>`, `<param>`, `<frameset>`, `<iframe>`, `<img>` (`lowsrc`), `<input>` and `<textarea>` (`autocomplete`, as a plain string). Left out on purpose, as they would say kweb does what it does not: `download`, `ping`, `draggable`, `spellcheck`, `loading`, the popover properties | `servo-script`: the elements' files under `dom/html/`, marked "(kweb) Attributes the standard has this element reflect"; bindings: their `.webidl` files |
| An embedder could run a script in a page only as the page, at one moment, and had no way to hear from it that the page could not use too | Script worlds, see below | `servo-script`: `dom/worlds.rs`, and where it is called from: `dom/html/document_structure/htmlheadelement.rs`, `dom/document/document.rs`, `event_loop/script_thread.rs`, `dom/globalscope/globalscope.rs`, `dom/window/window.rs`, `runtime/script_runtime.rs`; `servo-script-bindings`: `interface.rs` |
| `element.animate()` was there and did nothing: the element did not move, and the object it gave back had no `play()`, `pause()` or `cancel()`, no `finished` and no `onfinish`. A page that asked whether `animate` exists was told yes, used it, and waited for an end that never came | The `Animation` object keeps its time as the Web Animations standard has it (start time, hold time, playback rate) and hands the style engine its keyframes and where it is (`ScriptAnimationRequest`); the engine draws it with what it has for `@keyframes`. The object watches for its own end by a timer, settles `finished` and fires `finish` (`AnimationPlaybackEvent`). Also: `KeyframeEffect`'s `target`, `pseudoElement`, `composite`, the form of keyframes with a list for each property (a TODO in Servo), `getAnimations()` on elements and the document, and an effect's default of one iteration (it was none). Not done: `commitStyles()`, replacing of animations, an effect's own `easing` and `iterationStart`, other timelines; `getAnimations()` knows what scripts made, not what style sheets did | `servo-script`: `dom/animations/animation.rs`, `animationplaybackevent.rs`, `keyframeeffect.rs`, `animationeffect.rs`, `dom/document/animation_manager.rs`, `event_loop/timers.rs`; `stylo`: `servo/animation.rs`, `matching.rs`; `servo-script-bindings`: `Animation.webidl`, `AnimationPlaybackEvent.webidl`, `KeyframeEffect.webidl`, `Animatable.webidl` |
| A CSS animation with `animation-fill-mode: forwards` lost its end values at the first restyle after it had finished: finished animations were dropped from the element's set whatever their fill | They stay while they fill forwards | `stylo`: `matching.rs`, `servo/animation.rs` (`fills_forwards`) |
| CSS counters did not count: `counter()` and `counters()` wrote 0, and the properties were behind a switch for that reason | The layout counts (`counter-reset`, `counter-increment`, `counter-set`, in the order of the tree with `::before` and `::after`, scopes as CSS 2 has them, style containment), and what shows a counter is laid out again when its number changes. `counter(name, none)` is read | `servo-layout`: `counters.rs` (new), `dom_traversal.rs`, `layout_impl.rs`, `context.rs`; `servo-layout-api`; `servo-script`: `dom/window/window.rs`; `stylo`: `values/specified/counters.rs` |
| `contain`, `content-visibility` and `contain-intrinsic-size` did nothing ("TODO: We need to handle CSS Contain here"); the last two were for Firefox only. A box with `content-visibility: hidden` showed what is in it | Containment of layout, paint, size and style in the layout (its own formatting context, containing block of what is positioned in it, stacking context, clip at the padding edge, sizes as if empty or as `contain-intrinsic-size` says, counters of their own), also for query containers, which have that of size and style. `content-visibility: hidden` is not drawn and not there for the pointer; `auto` brings its containment and skips nothing. Not done: overflow of a box with layout containment still counts for scrolling around it; quotes | `servo-layout`: `style_ext.rs` (`containment`), `formatting_contexts.rs`, `display_list/paint_traversal.rs`, `display_list/stacking_context.rs`, `fragment_tree/box_fragment.rs`, `counters.rs`; `stylo`: `longhands.toml`, `shorthands.toml` |
| A scroll a page asked to be smooth was a jump (`scroll-behavior`, behind a switch; `scrollTo({behavior: "smooth"})`, `scrollIntoView`, a link to a place in the page): Servo waited for its renderer to learn it | The script side scrolls the box a little further every sixtieth of a second along an eased curve, for a time that grows with the distance; another scroll of the box ends it, the user's own too. The embedder can switch it off (`set_smooth_scrolling`, Kite's "Smooth scrolling"). Scroll promises are not there | `servo-script`: `dom/window/window.rs` (`perform_a_scroll`, `smooth_scroll_step`), `event_loop/timers.rs`, `event_loop/script_thread.rs` |
| Scroll snap was not there (`scroll-snap-type`, `scroll-snap-align`, `scroll-snap-stop`, `scroll-margin`, `scroll-padding` and their logical and short forms, all for Firefox only) | A scroll by a script goes to the nearest snap position; a scroll by the user is scrolled on to one when it has been at rest for a moment, the nearest in the direction it went (so a notch of the wheel leads on and not back); `scroll-snap-stop: always` holds; `proximity` within a third of the box. `scroll-margin` and `scroll-padding` also count for scrolling into view. Not done: snapping again when content changes under a box at rest, areas larger than the box, vertical writing modes for `block`/`inline` | `servo-script`: `dom/window/scroll_snap.rs` (new), `dom/window/window.rs`, `dom/window/scrolling_box.rs`, `dom/element/element.rs`, `dom/document/document_event_handler.rs`, `event_loop/script_thread.rs`; `stylo`: `longhands.toml`, `shorthands.toml`, `values/specified/box.rs` |
| `transform-box` was for Firefox only: percentages and the origin of a transform were always of the border box | `content-box` and `fill-box` take the content box (`stroke-box`, `view-box` and `border-box` the border box, as for a box of HTML) | `servo-layout`: `display_list/stacking_context.rs` (`calculate_transform_matrix`); `stylo`: `values/specified/transform.rs`, `longhands.toml` |
| `text-underline-offset` and `text-underline-position` were behind a switch and not drawn | The underline is moved by the offset, and to under the descenders for `under` (`from-font`, `left` and `right` are as `auto`) | `servo-layout`: `display_list/mod.rs`, `stacking_context.rs`, `paint_traversal.rs` |
| An `<svg>` in a page knew few of SVG's own properties, as CSS or as attributes: `paint-order`, `clip-rule`, `shape-rendering`, `text-anchor`, `vector-effect`, the markers, `stop-color`, `flood-color`, `lighting-color`, `color-interpolation` and their like were for Firefox only | They are read, mapped from their attributes, and written into the copy the SVG renderer draws (paint servers as `url(#id)`), so that it draws them | `stylo`: `longhands.toml`, `shorthands.toml`, `shorthands.rs`; `servo-script`: `dom/svg/svgelement.rs`, `dom/svg/svgsvgelement.rs` |
| The system fonts of the `font` shorthand (`caption`, `menu`, `status-bar` and their like) were for Firefox only | They are the system's interface font at the size browsers give them | `stylo`: `properties/shorthands.rs` |
| Properties and selectors whose right effect here is none were refused, so that a rule that also set them, or an `@supports` that asked for them, was dropped. In print only: `break-before`, `break-after`, `break-inside`, the `page-break-*` forms, `print-color-adjust`. Left to the browser by their standards: `text-decoration-skip-ink: auto` (and `none`), `scrollbar-gutter` (the scroll bars are laid over the page), `image-orientation: from-image` (what the decoder does), `forced-color-adjust` (no forced colours), the text after `/` in `content` (read aloud by nothing), SVG's values of `pointer-events` on boxes of HTML. Never matching: `:picture-in-picture`, `:xr-overlay`, `:past`, `:future` | Read, with no effect; `text-decoration-skip-ink: all`, `image-orientation: none` and their like, which the engine could not do, stay refused. `scrollbar-width` and `scrollbar-color` of the root element are told to the embedder, which draws the scroll bar (Kite's handle follows them) | `stylo`: `longhands.toml`, `shorthands.toml`, `servo/selector_parser.rs`, `values/specified/{text,box,ui}.rs`; `servo-layout`: `dom_traversal.rs` |
| Missing of the CSS object model: `CSSImportRule`'s `href`, `media`, `styleSheet`, `supportsText`; `StyleSheet.parentStyleSheet`; `CSSKeyframesRule.length` and its rules by index; `CSSKeyframeRule.keyText`; `HTMLImageElement.x` and `.y` | There | `servo-script`: `dom/css/cssimportrule.rs`, `stylesheet.rs`, `csskeyframesrule.rs`, `csskeyframerule.rs`, `dom/html/htmlimageelement.rs`; `servo-script-bindings`: the webidl files of the same names, `Bindings.conf` |
| `svg.viewBox` was not there (nor on `<symbol>` and `<pattern>`): a page that changed a picture's view box by `viewBox.baseVal`, as browserscore.dev does for its tab icon, got a `TypeError` | `SVGAnimatedRect`, whose `baseVal` is a `DOMRect` and `animVal` a `DOMRectReadOnly` as SVG 2 has it. Such a rectangle knows its element: its numbers are read from the attribute each time, and setting one writes the attribute. (`preserveAspectRatio`, the other half of `SVGFitToViewBox`, is not there.) | `servo-script`: `dom/svg/svganimatedrect.rs` (new), `svgsvgelement.rs`, `svgsymbolelement.rs`, `svgpatternelement.rs`, `dom/geometry/domrectreadonly.rs`, `domrect.rs`; `servo-script-bindings`: `SVGAnimatedRect.webidl`, `SVGFitToViewBox.webidl` (new), the three elements' webidl files, `Bindings.conf` |
| A `<style>` inside an `<svg>` was no style element: its rules were not followed, and since kweb writes the page's styles into the copy the SVG renderer draws, what they coloured was black | `SVGStyleElement`: its text becomes a style sheet of the document, parsed whenever the text changes (the HTML parser does not say when it closes an element of SVG). The element is kept out of the copy the renderer reads, whose own CSS took `display: none` of a nested rule for the whole picture's. No `@import` | `servo-script`: `dom/svg/svgstyleelement.rs` (new), `svgsvgelement.rs`, `dom/element/create.rs`, `element.rs`, `dom/node/node.rs`, `virtualmethods.rs`; `servo-script-bindings`: `SVGStyleElement.webidl` (new), `Bindings.conf` |
| A `transform` (or `translate`, `rotate`, `scale`) that CSS gives a shape in an `<svg>` did nothing: a ring drawn by a turned, dashed circle started at the wrong place | Written into the copy as a `transform` attribute, about the origin and box that `transform-origin` and `transform-box` name (`fill-box` for circles, ellipses, rectangles and lines). What is in an `<svg>` turns about `0 0` unless told otherwise, as the standard's style sheet has it | `servo-script`: `dom/svg/svgsvgelement.rs` (`transform_for_the_renderer`); `servo-layout`: `stylesheets/servo.css` |
| An SVG picture was stretched to the size it was asked for: a round icon in a box that is not square was an ellipse | Fitted as its `preserveAspectRatio` says, whole and in the middle by default (`SvgFit`, read from the root's tag, since the renderer does this for the document's own size only). An `<svg>` in a page without a `viewBox` is left as it was | `servo-net`: `image_cache.rs` |
| `1lh` was 0 wherever `line-height` was `normal`, which is nearly everywhere: an icon sized `1lh` was not there | From the font, as lines of text are laid out (`FontMetricsProvider::normal_line_height`) | `stylo`: `device/servo.rs`; `servo-layout`: `layout_impl.rs` |
| `@counter-style` was read for Firefox only, and its rule object was an `unimplemented!()` | Read, and layout numbers by it: markers and `counter()`, every system, `extends` (a built-in style too), `range`, `pad`, `negative`, `prefix`, `suffix`, `fallback`. A rule without the symbols its system needs stays a rule and defines no style, as the standard has it (the style engine dropped it). `CSSCounterStyleRule` reads and sets each descriptor | `servo-layout`: `counter_styles.rs` (new), `lists.rs`, `dom_traversal.rs`; `stylo`: `stylesheets/rule_parser.rs`, `counter_style/mod.rs`; `servo-script`: `dom/css/csscounterstylerule.rs` (new), `cssrule.rs`; `servo-script-bindings`: `CSSCounterStyleRule.webidl` (new), `Bindings.conf` |
| Missing: `Animation.commitStyles()`, `AnimationTimeline.duration`, `window.viewport`, the `pagereveal` event and `PageRevealEvent`, `ContentVisibilityAutoStateChangeEvent` | There. `commitStyles()` writes the computed values of the animation's properties into the `style` attribute; `pagereveal` goes to the window the first time a document is drawn, with no view transition; `viewport.segments` is null (one screen, one piece); the content-visibility event is never sent, since kweb never leaves contents out | `servo-script`: `dom/animations/animation.rs`, `keyframeeffect.rs`, `animationtimeline.rs`, `dom/window/viewport.rs` (new), `window.rs`, `dom/event/pagerevealevent.rs`, `contentvisibilityautostatechangeevent.rs` (new), `dom/document/document.rs`, `event_loop/script_thread.rs`; `servo-script-bindings`: the webidl files; `stylo_atoms`: `static_atoms.txt` |
| More that is read with no effect, by the same rule as the row above on such properties: `orphans`, `widows` and the values `avoid-page`, `recto`, `verso`, `avoid-column`, `column` of `break-before` and `break-after` (no pages, one column), `overflow-anchor` (kweb never keeps a reader's place while things above change size, with either value), `color-rendering` (a hint), `forced-color-adjust: preserve-parent-color` (no forced colours), `pointer-events: bounding-box` (as SVG's other values) | Read | `stylo`: `properties/longhands.toml`, `counted_unknown_properties.py`, `data.py`, `values/specified/box.rs`, `color.rs`, `ui.rs`, `svg.rs`, `values/computed/svg.rs`, both `mod.rs` |
| `@page` was read for Firefox only, and its rule object was an `unreachable!()`: a sheet with page rules lost them, and a script that walked such a sheet's rules would have ended the page | Read and kept, with `size`, `page-orientation` and the `page` property (in the style struct of the columns, so that an element's style does not grow by a pointer for what only print uses), and the rules for a page's margins, which take the properties of a style rule (only those of a page rule were let in, which left them empty). `CSSPageRule`, `CSSPageDescriptors`, `CSSMarginRule`. A declaration object parses as its rule's kind, and a property that kind may not hold is refused when a script sets it. Properties of `@page` alone are not properties of an element's `style`. No effect: nothing is printed | `stylo`: `stylesheets/rule_parser.rs`, `properties/longhands.toml`, `properties.mako.rs`, `build.py`, `declaration_block.rs`; `servo-script`: `dom/css/csspagerule.rs`, `csspagedescriptors.rs`, `cssmarginrule.rs` (new), `cssrule.rs`, `cssgroupingrule.rs`, `cssstyledeclaration.rs`; `servo-script-bindings`: three webidl files (new), `Bindings.conf`; `crates/kweb/src/engine.rs` |
| Of the CSS Typed Object Model there were two interfaces, for paint worklets only, as a string with a name | The model, for windows: numeric values (`CSSUnitValue`, `CSSMathSum`, `-Product`, `-Negate`, `-Invert`, `-Min`, `-Max`, `-Clamp`, `CSSNumericArray`) with their arithmetic, types, unit conversion and parsing; `CSSKeywordValue`, `CSSUnparsedValue`, `CSSVariableReferenceValue`, `CSSImageValue`; `CSSTransformValue` and its eight functions with `toMatrix()`; `StylePropertyMapReadOnly` and `StylePropertyMap` as another way to read and set a style declaration (`attributeStyleMap`, `computedStyleMap()`, a rule's `styleMap`); `CSS.px()` and the other 62 unit functions. What is worked out is in `typed_om.rs`, on plain values; the objects are put together as the standard has it, so that a sum holds the very objects that were added. A value is made an object from its text: one word a keyword, a number or a `calc()` a numeric value, a `transform` its functions, what has a `var()` unparsed, a picture an image value, anything else a `CSSStyleValue` that says its text. The subclasses of the math values and of the transform functions hold nothing of their own (their base class has the values), which keeps them to a page each | `servo-script`: `dom/css/typed_om.rs` and 26 files for the classes (new), `cssstylevalue.rs`, `stylepropertymapreadonly.rs`, `css.rs`, `cssstylerule.rs`, `dom/html/htmlelement.rs`, `dom/svg/svgelement.rs`, `dom/element/element.rs`; `servo-script-bindings`: 26 webidl files (new), `CSSStyleValue.webidl`, `StylePropertyMapReadOnly.webidl`, `CSS.webidl`, `ElementCSSInlineStyle.webidl`, `CSSStyleRule.webidl`, `Bindings.conf` |
| Scroll-driven animations were not there: `animation-timeline` was read and did nothing, the timeline properties were for Firefox only, and there was no `ScrollTimeline` | An animation of the style engine can be moved by a number in place of the clock (`ScrollDriven`): how far the scroll is through the animation's range. Such an animation has no duration, does not iterate by itself, never ends, and asks for no ticks. Script works the number out before each frame, and once more after the layout of the frame, from the layout: how far a box is scrolled and can be, where an element is in it, and the named ranges (`cover`, `contain`, `entry`, `exit`, the crossings). A timeline is found from the style (`scroll()`, `view()`, a name given by `scroll-timeline-name` or `view-timeline-name` on the element or an ancestor, or reached by a `timeline-scope`) or from the `ScrollTimeline` or `ViewTimeline` a script gave. Two faults of the style engine that this showed: a change of the timeline or the range alone was not a change of the element's animations, and an animation that a new style cancels left its last values on the element until something else restyled it | `stylo`: `servo/animation.rs`, `properties/longhands.toml`, `shorthands.toml`, `shorthands.rs`, `properties.mako.rs`; `servo-script`: `dom/animations/scroll_driven.rs`, `scrolltimeline.rs`, `viewtimeline.rs` (new), `animation.rs`, `animationtimeline.rs`, `dom/document/animation_manager.rs`, `document.rs`, `dom/element/element.rs`, `event_loop/script_thread.rs`; `servo-script-bindings`: `ScrollTimeline.webidl`, `ViewTimeline.webidl` (new), `AnimationTimeline.webidl`, `Animation.webidl`, `Animatable.webidl`, `Bindings.conf`; `crates/kweb/src/engine.rs` |
| View transitions were not there: `document.startViewTransition` did not exist, so a page that changes what it shows through it (as the standard has pages ask first, `if (document.startViewTransition)`) changed at once, and `view-transition-name` was behind a switch that nothing set | `document.startViewTransition()` with its `ViewTransition` (`updateCallbackDone`, `ready`, `finished`, `skipTransition()`, `types`), `document.activeViewTransition`, `view-transition-name`, `view-transition-class`, `:active-view-transition`, `:active-view-transition-type()`, and the tree of pseudo-elements a transition is drawn with: `::view-transition`, `::view-transition-group()`, `-image-pair()`, `-old()`, `-new()`, with `*` and classes in their brackets. **The pictures:** WebRender can keep what a stacking context draws as a picture (a "snapshot"), which Servo did not use. The page and each named element are captured as they are (over two frames: a picture can be drawn from the frame after the one it was taken with, so the named elements come first and the page without them second; that second frame stays up while the callback runs and looks as the page did). After the callback the named elements are captured with every frame in place of being drawn. **The pseudo-elements** are elements: `<div>`s in a shadow tree of the user agent's on the root element (the page's content goes through a slot in it), each marked with the pseudo-element it stands for, as Servo does for `::placeholder`. So the page's rules style them, they are laid out, animated by CSS and by scripts and painted like any element; the two pictures are replaced content. For that the style engine's pseudo-elements, which had no arguments, got names: a number for a name and its classes kept in a table (`PtName`), so that a pseudo-element stays a small copied thing as all of Servo expects. Rules for one name are matched by the name (they share the map of their kind: `has_argument()`), `@keyframes` a page names in such a rule are looked up in the document and not in the user agent's tree, and each pseudo-element inherits from the one it is in. What the standard has the user agent say is in `servo.css`, and for each transition in a sheet of its own made by script (where a group is and how large, and the animation from where it was). The transition's layer is painted after the page and is no part of the page's picture. A transition ends when no animation runs on its tree any more. `getComputedStyle(root, "::view-transition-…")` and `root.animate(…, { pseudoElement })` reach the elements. A callback that takes more than four seconds, a second transition, a hidden page, two elements of one name, or a change of the viewport's size give the transition up, as the standard says. Not there: `view-transition-group` and `::view-transition-group-children()` (groups within groups); transitions between documents (`@view-transition`); animation events of the pseudo-elements; a group takes its place from its element's border box, without the element's own transform | `servo-paint-api`: `lib.rs` and `servo-paint`: `painter.rs` (a snapshot's key is registered and given up); `servo-layout-api`: `lib.rs` (`ViewTransitionPaint`, `Layout::set_view_transition`, `set_view_transition_style`), `layout_node.rs`; `servo-layout`: `layout_impl.rs`, `display_list/mod.rs` and `paint_traversal.rs` (the captures, the layer), `replaced.rs`, `style_ext.rs` (a named element is a stacking context), `stylesheets/servo.css`; `stylo`: `servo/selector_parser.rs` (`PtName`, the pseudo-elements, the pseudo-classes), `stylist.rs`, `properties/longhands.toml`; `servo-script`: `dom/viewtransition.rs`, `viewtransitiontypeset.rs` (new), `dom/document/document.rs`, `event_loop/script_thread.rs` (the standard's "perform pending transition operations" and "rendering is suppressed for view transitions", both a TODO), `event_loop/timers.rs`, `layout_dom/servo_dangerous_style_element.rs`, `servo_dangerous_style_document.rs`, `servo_layout_node.rs`, `dom/node/node.rs`, `layout_dom.rs`, `dom/raredata.rs`, `dom/window/window.rs`, `dom/animations/keyframeeffect.rs`, `animation.rs`; bindings: `webidls/ViewTransition.webidl` (new), `Bindings.conf`; switched on in `crates/kweb/src/engine.rs` |
| A style sheet that changed while a CSS animation ran sent the animation astray: the keyframes were worked out again from the element's style of that moment, the animation's own values in it, so a keyframe that leaves a property to the element's style (an animation with only a `from`, or only a `to`) took the half-way value for it and went on from there to somewhere else | The keyframes are worked out from the style without the element's animations | `stylo`: `matching.rs`, `style_resolver.rs` (`style_without_animations`) |
| `@keyframes` in a style sheet of the user agent's ended the page's script thread when an animation by them started: their declarations were read under the lock of the author's sheets ("called with a guard from an unrelated SharedRwLock"). Servo's own sheets had none | They are read under the lock they are of (`Locked::guard_among`) | `stylo`: `shared_lock.rs`, `servo/animation.rs` |
| CSS anchor positioning was not there. The style engine reads all of it for Firefox, and for Servo two of its properties behind a switch nothing set; Servo's layout had `unreachable!()` wherever an `anchor()` could arrive, and a script that walked a sheet with an `@position-try` rule ended the page (`unimplemented!()`) | All of it is switched on, and laid out. **Style:** `anchor-name`, `anchor-scope`, `position-anchor`, `position-area`, `position-try-fallbacks`, `position-try-order`, `position-try`, `position-visibility`, `anchor()`, `anchor-size()`, `anchor-center`, `@position-try`; the style engine's own way to a fallback's style (`resolve_position_try`) and its resolution of anchors in `calc()` were for Firefox only and are now for both (`AnchorResolver`: Firefox asks its layout through functions of its own). A box that is not absolutely positioned gets the functions' fallback values when it is styled. **Layout** (`anchor.rs`, new): Servo lays out the positioned boxes of a containing block when that block's content is laid out; the anchors are found in the content's fragments there, and each box that uses anchors is laid out by a style in which the functions have become lengths. Such boxes are laid out one after the other, so that one can be another's anchor. `position-area` makes a part of the grid around the default anchor the box's containing block and gives its default alignment; `anchor-center` is an alignment of its own. A box with fallbacks is laid out by each of their styles in turn (worked out when the element is styled, kept by node) until it fits; `position-try-order` sorts them by the room they leave. `position-visibility` hides a box (not painted, not hit) that fits nowhere, whose anchor is missing, or, by default, whose anchor is scrolled out of sight. `anchor-scope` keeps names within an element. **Scrolling:** an anchor in a box that scrolls is where the scroll has taken it, a `position: fixed` box is held by the viewport while its anchor goes with the page, and a scroll that moves an anchor against its box has the page laid out again (`Layout::anchors_scrolled`). While a document has such boxes, no part of it is laid out by itself ("layout roots"). **Scripts:** `CSSPositionTryRule`, `CSSPositionTryDescriptors`. Also: the spellings `x-self-start` and their like of an earlier draft, which pages use; `anchor-center` in `justify-items` and `align-items`. Not there: an anchor a box has without being told (a popover's button: Servo has no popovers); transforms (an anchor is where its box is laid out); anchors and boxes in different shadow trees are not kept apart; the fallbacks are tried by the box's own overflow of its containing block, not by what it would cover | `stylo`: `servo/anchor.rs` (new), `values/computed/length_percentage.rs`, `stylist.rs`, `style_adjuster.rs`, `properties/longhands.toml`, `shorthands.toml`, `shorthands.rs`, `values/specified/position.rs`, `align.rs`; `servo-layout`: `anchor.rs` (new), `positioned.rs`, `context.rs`, `layout_impl.rs`, `traversal.rs`, `style_ext.rs`, `sizing.rs`, `flow/mod.rs`, `taffy/stylo_taffy/convert.rs`, `fragment_tree/box_fragment.rs`, `display_list/paint_traversal.rs`; `servo-layout-api`: `lib.rs`; `servo-script`: `dom/css/csspositiontryrule.rs`, `csspositiontrydescriptors.rs` (new), `cssrule.rs`, `cssstyledeclaration.rs`, `dom/document/document.rs`; bindings: `webidls/CSSPositionTryRule.webidl`, `CSSPositionTryDescriptors.webidl` (new), `Bindings.conf`; switched on in `crates/kweb/src/engine.rs` |
| Multi-column layout was one column: `column-count` and `column-width` were read (behind a switch kweb sets) and the box laid out as any other; `column-rule` and `column-fill` were for Firefox only. Servo has no fragmentation at all: a box is laid out in one piece | Columns, done after the layout, on fragments (`flow/multicol.rs`, new). The content is laid out as one column of the columns' width. Where it may be cut is found: between lines and between boxes, not through a line or a box that cannot be in two places (replaced, a table, a flex or grid container, `break-inside: avoid`), by `orphans` and `widows`, and where `break-before` or `break-after` say `column` or `always`. The height is the container's, or for balanced columns the least by which the content needs no more columns than there are. Then each column gets the fragments of its part under a fragment that puts them in the column's place, as they are: no fragment is moved or changed, since the boxes keep them. A box that is in two columns is cut into pieces, each a box with the children of its column and no border where it is cut; the box's own fragment lists them (`BoxFragment::pieces`), and who asks for an element's fragments is given the pieces (`getClientRects()` has one rectangle for each). Margins at a column's end are in no column; room under a box's content, from a height of its own, is. The rules between columns are boxes with a left border. A child with `column-span: all` lies across, with rows of columns before and after it. Not done: vertical writing modes (one column, as before); a break within a table, a flex or grid container or another multi-column box; `column-span` deeper than a child; `break-before: avoid` and its like | `servo-layout`: `flow/multicol.rs` (new), `flow/mod.rs`, `fragment_tree/box_fragment.rs` (`pieces`, `piece`), `dom.rs`; `stylo`: `properties/longhands.toml`, `shorthands.toml`, `shorthands.rs`, `values/specified/box.rs` |
| Motion path was not there: `offset-path` was read behind a switch nothing set and did nothing, the other `offset-*` properties and the shorthand were for Firefox only | A box with a path is moved by a transform, between `scale` and `transform` as the standard has it (`motion_path.rs`, new): the path is built in the box of the containing block that the property names (`path()` goes to the curve library as text; rays, circles, ellipses, rectangles with round corners and polygons are built), measured, and the box's anchor put on the point at `offset-distance`, turned to the path's direction there. A box learns the boxes of what holds it when that takes its overflow and when it is drawn (`BoxFragment::tell_children_the_boxes_of_their_paths`), so a moved box counts in the scroll area. A change of an `offset-*` property costs no layout | `stylo`: `properties/longhands.toml`, `shorthands.toml`, `shorthands.rs`, `servo/restyle_damage.rs`; `servo-layout`: `motion_path.rs`, `fragment_tree/box_fragment.rs`, `fragment_tree/fragment_tree.rs`, `display_list/stacking_context.rs`, `style_ext.rs` |
| `rotate` and `scale` were applied in the wrong order (the box was turned first and then stretched along the page's axes) | Scaled, then turned, as the standard has it | `servo-layout`: `display_list/stacking_context.rs` |
| `font-variant-caps` had `small-caps` only, always made up of smaller capitals, also for a font with small capitals of its own, and only for a to z | Every value, with the font's own glyphs where its `GSUB` table has the features (`smcp`, `c2sc`, `pcap`, `c2pc`, `unic`, `titl`) and the standard's fallbacks where not; made-up small capitals for every letter with one capital | `servo-fonts`: `font.rs`, `font_context.rs`, `shapers/mod.rs`; `servo-fonts-traits`: `font_descriptor.rs` |
| With a font found by fallback (the family named is not there), capitals after a small letter in `small-caps` text came out as small as the small capitals: the fallback was remembered as the smaller font that stands in | The font itself is remembered | `servo-fonts`: `font.rs` |
| A smaller font made for small capitals and a font of that same size asked for as such were one entry of the font cache, so whichever came first decided what both drew | The stand-in is marked in its descriptor | `servo-fonts-traits`: `font_descriptor.rs`; `servo-fonts`: `font_context.rs` |
| Italic or oblique text in a family with no such face was upright ("TODO: Add support for synthetic italics"); `font-synthesis` and three of its four properties were behind a switch | The glyphs are slanted by the renderer (not those of a font of colour pictures), unless `font-synthesis-style` forbids it; `font-synthesis-small-caps` forbids made-up small capitals. The slant travels to the painter as a bit among the font instance's flags that WebRender does not use (`paint_api::SYNTHETIC_OBLIQUE`), where it becomes WebRender's option for it | `servo-fonts`: `font.rs`, `font_context.rs`; `servo-paint-api`: `lib.rs`; `servo-paint`: `painter.rs` |
| Container queries of the scroll state were not there: the style engine read `container-type: scroll-state` behind a switch nothing set, and no `scroll-state()` in `@container` | `@container scroll-state(…)` with `stuck`, `scrollable`, `snapped` and `scrolled`. The style engine reads the query and answers it from a note of each container's state; the layout says, from its scroll tree, where a sticky box is moved to stay inside an edge and where a box can still be scrolled to by the user (for the root element: the viewport); script adds what a scroller snaps to (the snap code's own positions) and the direction of the last scroll, notes the states when the page is drawn, after the layout or a scroll, and has what is inside a container whose state changed styled again and the page laid out once more | `stylo`: `queries/condition.rs` (`ScrollStateQuery`), `queries/feature.rs`, `stylesheets/container_rule.rs` (`ContainerScrollState`), `dom.rs`; `servo-layout-api`: `lib.rs` (`scroll_states`); `servo-layout`: `display_list/stacking_context.rs` (`ScrollStateBox`), `layout_impl.rs` (`scroll_state_containers`); `servo-script`: `dom/window/scroll_state.rs`, `dom/window/scroll_snap.rs` (`snap_targets`), `dom/window/window.rs`, `dom/document/document.rs` (`update_the_rendering`), `event_loop/script_thread.rs`, `layout_dom/servo_dangerous_style_element.rs` |
| `font-size-adjust` (behind a switch) and `size-adjust` of `@font-face` (read) did nothing | A font is made at the size they give: the face's `size-adjust` times the size, and for `font-size-adjust` the size at which the font's own x-height, cap height (from `OS/2`), width of `0` or of `水` is the given part of the font size | `servo-fonts`: `font_context.rs`, `font.rs`; `servo-fonts-traits`: `font_descriptor.rs` |
| `font-variant-emoji` was behind a switch and did nothing | `text` and `emoji` choose the font for a character that has both forms as the selector characters do | `servo-fonts`: `lib.rs`, `font.rs` |
| `document.fonts` had no `status` and fired no events; there was no `FontFaceSetLoadEvent`, no `FontFace.variant`, and `CSSFontFaceDescriptors` had no `sizeAdjust` | There, for the font faces a script loads | `servo-script`: `dom/css/fontfaceset.rs`, `fontfacesetloadevent.rs` (new), `fontface.rs`, `cssfontfacedescriptors.rs`; bindings: `webidls/FontFaceSet.webidl`, `FontFace.webidl`, `CSSFontFaceDescriptors.webidl` |

And by Acid3's subtests:

| Acid3 | What was wrong | The fix | Where |
|---|---|---|---|
| 02 | A `NodeIterator` lost its place when a node it stood on was removed, by a filter of its own for one | The DOM standard's "candidate reference" and "NodeIterator pre-remove steps": a document tells its iterators before a node goes | `servo-script`: `dom/node/nodeiterator.rs`, `node.rs`, `dom/document/document.rs`; `servo-script-bindings`: `codegen/Bindings.conf` |
| 40, 42 | After a child was added, removed or moved, selectors that look at siblings (`:nth-last-of-type()`, `~`, `+`, `:first-child`) were matched anew for the elements they name but not for what is below those | The whole subtree is matched anew | `servo-script`: `dom/element/element.rs` (`children_changed`) |
| 46 | `@media (color)`, `(monochrome)` and `(color-index)`, and their `min-`/`max-` forms, were unknown and so never matched | The three media features | `stylo`: `servo/media_features.rs`; `stylo_atoms`: `static_atoms.txt` |
| 59 | Removing a `<button>`'s `type` attribute left the type it had | It falls back to `submit` | `servo-script`: `dom/html/form_controls/htmlbuttonelement.rs` |
| 64 | `HTMLObjectElement.data` did not exist | Reflects the `data` attribute as an address | `servo-script`: `dom/html/embedded_content/htmlobjectelement.rs`; bindings: `webidls/HTMLObjectElement.webidl` |
| 70 | Bytes that are not valid in an XML document's encoding became replacement characters | They are a fatal error: the document ends before them | `servo-script`: `dom/servoparser/encoding.rs`, `mod.rs`, `xml.rs` |
| 75 | `SVGRectElement` had none of its lengths (`x`, `y`, `width`, `height`, `rx`, `ry`) | They are there, as `SVGAnimatedLength` with `SVGLength` values that reflect the attributes | `servo-script`: `dom/svg/svglength.rs`, `svganimatedlength.rs` (new), `svgrectelement.rs`; bindings: two new `.webidl` files and `SVGRectElement.webidl` |
| 77 | `SVGTextContentElement.getNumberOfChars()` did not exist | Counts the element's text | `servo-script`: `dom/svg/svgtextcontentelement.rs`; bindings: `webidls/SVGTextContentElement.webidl` |
| 80 | An end tag that did not match the open element was passed over in XML, and scripts after it ran | A fatal error: nothing after it is added to the document or run | `servo-script`: `dom/servoparser/mod.rs`, `xml.rs`, `html.rs` |
| 69, 74, 79, and 16's picture | `<object>` never loaded anything: no nested page, no picture, no `load` event, no `contentDocument` | An `<object>` shows the document or picture its `data` names, see below | `servo-script`: `dom/html/embedded_content/htmlobjectelement.rs`, `htmliframeelement.rs`, `dom/window/window.rs`, `dom/document/document.rs`, `dom/servoparser/mod.rs`; bindings: `webidls/HTMLObjectElement.webidl` |
| 69 | An SVG file that was navigated to (in a tab, a frame, an `<object>`) became a page with a picture in it, without the file's elements | It is an XML document, as the standard has it | `servo-script`: `event_loop/script_thread.rs`, `dom/servoparser/mod.rs` |
| 74 | `getSVGDocument()` did not exist on `<iframe>` and `<object>` | There on both | `servo-script`: `dom/html/embedded_content/htmliframeelement.rs`, `htmlobjectelement.rs`; bindings: `webidls/HTMLIFrameElement.webidl`, `HTMLObjectElement.webidl` |

### How `<object>` shows a document or a picture

All that a nested page needs (a browsing context, a pipeline, its place in the
constellation) Servo has for `<iframe>`, in about twenty files that know only that
element. An `<object>` gets it by having an `<iframe>` of its own: in a shadow tree
that belongs to the engine (as `<details>` and the form controls have one), made when
the element first has something to load. An `<img>` in the same tree shows a picture.

- **What it is, is decided by what arrives**, as the standard has it, not by the
  address: Acid3's `support-b.png` is an HTML page. The iframe does the fetching, out
  of sight (`display: none`). When it has loaded, `frame_loaded` looks at the result:
  a failed load or a status from 400 fires `error` and shows the fallback content; a
  document (HTML, XML, SVG, plain text) stays in the iframe, which is then shown; a
  picture is handed to the `<img>` and the iframe is dropped; anything else shows the
  fallback content.
- **What is not fetched at all:** an element without a `data` attribute, with a `type`
  that is neither a document's nor a picture's, or with an address that is not `http`,
  `https`, `file`, `blob` or `data` (never `javascript:`).
- **To pages the object is the container.** `contentDocument`, `contentWindow` and
  `getSVGDocument()` are the inner iframe's. The nested page's `frameElement` is the
  object. The object fires `load`, or `error`; for a picture the `<img>` fires them at
  it, as the one inside `<input type=image>` does. Neither inner element can be found
  from the page: the shadow tree is closed, and `shadowRoot` is null.
- **Fallback content** (the element's children) is in a slot of that tree: assigned to
  it when there is nothing to show, left out of it while something is shown or
  loading. An object that never had anything to load has no shadow tree at all and is
  what it was before.

### How masks are painted

A mask shows an element where the mask's picture is opaque. Painting that in general
needs the element drawn into a layer of its own and that layer combined with the
picture. For an element that paints nothing but one colour there is a shorter way
that gives the same: the picture itself, drawn in that colour. `build_masked_background`
does that, with a colour filter that keeps the picture's alpha and replaces its colour.
Size, position and repeating of the mask go through the same code as a background's
(`background::place_layer`).

### How polygons clip

The clips Servo's layout has are rectangles, with or without round corners. A convex
polygon is what lies on the inner side of each of its sides, and the inner side of a
side is a rectangle in a coordinate space turned so that the side lies along its x
axis. `add_clips_for_convex_polygon` makes such a space for each side, with one clip
in it.

WebRender clips rightly by a clip in a space around what is clipped, and wrongly by
one in a space beside it (the first attempt, which put the lines in the wrong places).
So the turned spaces are nested around the element, each followed by one that turns
back, and the element is painted in the innermost: its coordinates mean what they
did, and every clip is in a space around it.

A polygon that is not convex clips nothing, as before.

### How visited links are kept from pages

A page that could ask whether a link is visited could ask where the user has been. So
the style engine (as in Firefox, whose engine this is) styles a link twice: once as
everything gets to see it, with `:link` matching and `:visited` not; and once more as
a visited link, into a second style of colours only
(`ComputedValues::visited_style`). Servo had this switched off and its matching said
"never visited". Now:

- `:link` and `:visited` match by the pass that asks (`VisitedHandlingMode`), not by the
  link. Computed styles, `matches()` and `querySelector()` use the ordinary pass.
- Whether a link is visited is a state of the element (`ElementState::VISITED`), set
  from the record in `visited.rs` when its `href` changes and when an address is newly
  recorded. It decides only which of the two styles layout paints with
  (`display_list::style_for_colors`): text, background, border, outline and
  text decoration colours.
- The record is every address a document was loaded from in this process, plus what
  the embedder adds (`script::add_visited_link`, which kweb hands on as
  `kweb::add_visited`). Kite gives it its history when the engine starts, adds each
  visit, and hands it over anew when history is removed (`crates/kite/src/kwebview.rs`).

Known limits of these fixes:

- **Polygon clips:** convex polygons only. `path()` and `shape()` clip nothing.
- **Masks:** only on elements with a plain background colour and pictures as masks. A
  masked element with a background picture, or a gradient as mask, is painted without
  the mask, as before. What else a masked element paints (a border, its children) is
  not masked. `mask-clip`, `mask-origin`, `mask-mode` and `mask-composite` are not in
  Servo's style engine.
- **Visited links:** of the colours that may differ, `fill`, `stroke`, `caret-color`,
  `column-rule-color` and text emphasis are not painted from the visited style yet.
  Timing differences between painting a visited and an unvisited link are not hidden.
  An address added by the embedder shows on pages already open only when they are
  next styled anew.

- **SVG lengths** convert between absolute units and user units. A length in `%`, `em`
  or `ex` gives its number and unit, but its `value` in user units throws
  `NotSupportedError`: that needs the viewport and the font, which are layout's to know.
  `animVal` always equals `baseVal`, as Servo animates no attributes.
- **`getNumberOfChars()`** counts all of the text, also where white space collapses or
  part of it is not displayed.
- **A broken XML document** is cut off at the error. Other browsers show an error
  message in its place.
- Of what xml5ever reports, only the mismatched end tag is taken as fatal. Its other
  messages are not all well-formedness errors.
- **A picture in an `<object>` is fetched twice**: once by the iframe that finds out
  what it is, then by the `<img>`, which as a rule gets it from the cache.
- **An `<object>`'s size** follows its `width` and `height` attributes; without them a
  document is 300 by 150 and a picture its own size. A size given by a style sheet
  does not reach what is inside, and the element is an inline box around it rather
  than a box of that size itself (its `offsetHeight` is a line's).
- **A resource of another origin** in an `<object>` cannot be looked at after loading.
  It is taken as loaded, and as a document unless its address ends like a picture's.
- **An SVG file as a document** is drawn by the same code as an `<svg>` element in a
  page. Its scripts run now, which they did not while it was a picture.

### Script worlds

For a browser's own scripts in pages (kweb's `UserScript`, `View::evaluate_in`,
`Event::Message`): extensions' content scripts, plugins, the content blocker,
developer tools.

- **A world** is a second global object for one window, made when first used
  (`create_world_object` in the bindings' `interface.rs`): a plain global with the
  standard objects of its own and nothing of the DOM, in the window's compartment and
  with its principals, so the two hand each other objects as they are. Its window and
  its number are in two of its reserved slots. The window keeps its worlds alive
  (`Window::world_objects`).
- **Wherever Servo asks which global it is in** (`GlobalScope::from_current_realm`,
  `from_object`, the incumbent global, promise jobs, callbacks), a world answers with
  its window: the two places that turn a global object into a `GlobalScope`
  (`global_scope_from_global` and `_static`) look for a world first. That is the whole
  of what makes promises, timers, events, observers and `fetch` work from a world.
- **The page's names**: a script run when the world is made puts a proxy in the
  world's prototype chain that looks names up on the window, with the window as the
  receiver (the DOM's getters refuse any other), and calls the window's functions on
  the window when they are called on the world or on nothing (`globalThis.setTimeout`).
  An assignment to a name the window has goes to the window, any other makes a name of
  the world's.
- **The channel**: `__kwebPost(level, text)` is a native function of each world, and
  the world's `console` is made of it. What it is given goes out as a console message
  that begins with a mark made anew in each run and shown to no script
  (`world_message_prefix`), so an embedder can tell it from anything a page writes.
  With it come the world's number, the document's address and whether it is the top one.
- **When scripts run** (`run_world_scripts`): at the start, as a task that runs once
  the document has its root and head, before any script of the document's (noted per
  address: a frame begins as `about:blank` and its document arrives in the same
  window); before `DOMContentLoaded` is fired; and after it. The list is one for the
  process (`set_world_scripts`), read each time.
- **Running code later**: the embedder's "evaluate" takes a first line
  `//kweb:<world>:<a|t>[:<world>]`: the world to run in, whether in the frames of the
  same script thread too, and optionally a world whose `__kwebFormat(value, error)`
  is given the outcome and answers in its place (for a developer console: the page's
  value, described by code the page has no part in).
- **Making code from strings** (`eval`) in a world is not held to the page's Content
  Security Policy.

Limits. A world keeps names apart and is not a security boundary: there is one
JavaScript object for each DOM object, shared by the page and every world, so a page
that replaced a DOM method receives what a world's script passes to it. Chromium and
Firefox give each world its own wrapper for every object; that is the real fix and a
large one. An error thrown at the top of a world's script is reported on the page's
console. Frames from another site live in another script thread and are not reached by
"evaluate" (user scripts do run in them).

## The four older rules

Four of Acid3's subtests check what the standards have changed since the test was
written in 2008. A browser that follows today's standards fails them: Chrome scores 97
and Firefox 96 (by Wikipedia's Acid3 article, November 2026), and so does kweb, 96,
with nothing but the fixes above.

| Acid3 | What the test wants | What the standard says today |
|---|---|---|
| 22 | `createElement('di<v')` throws: an element's name has to be an XML name | Nearly any name the HTML parser would make an element of is let through (DOM, 2025) |
| 23 | `createElementNS(null, ':div')` throws a `NamespaceError`, and `'di<v'` an `InvalidCharacterError`: a qualified name has to be an XML qualified name | `'di<v'` is let through; a bad prefix is an `InvalidCharacterError` |
| 25 | `createDocumentType('a:', '', '')` throws a `NamespaceError` | A doctype's name is only checked for white space, NUL and `>` |
| 35 | A document's root element does not match `:first-child` | An element without a parent matches `:first-child` and its like (Selectors 4) |

kweb can follow the older rules instead, all four together, by one switch:
`script::set_acid3_rules`, which kweb sets from `Config::acid3_rules` and Kite from
the setting `engine.kwebAcid3Rules` (Settings → Browsing; on unless switched off).
With it Acid3 scores 100. Where they are:

- **Names** (22, 23, 25): `servo-script`, `dom/bindings/domname.rs`: the XML name and
  qualified name checks, applied before today's in `validate_and_extract`,
  `Document.createElement` and `DOMImplementation.createDocumentType`.
- **The root element** (35): `servo-script`,
  `layout_dom/servo_dangerous_style_element.rs`, `ignores_nth_child_selectors`: an
  element with no parent element, unless it is the top of a shadow tree, matches none
  of `:first-child`, `:last-child`, `:only-child`, `:nth-child()` and the `-of-type`
  ones.

This is what all browsers did until a few years ago, so pages are not known to
depend on the newer behaviour. It is still a departure from the standards of today,
which is why it is a switch.

### The picture

Scoring is one half of Acid3; the other is that the page looks like its reference
rendering. With the older rules on, kweb's picture of the test and its picture of the
reference page are the same but for two pixels on the page's left edge, which differ
by a shade of dark blue that is not to be seen (34 and 46 of 255 in one channel).

### What the older rules cost

Measured with the rules off and on (three runs each, the middle one given; a debug
build with optimised dependencies, 22 000 elements in the page):

| | Off | On | |
|---|---|---|---|
| `createElement('div')`, 300 000 times | 191 ms | 199 ms | 25 ns more a call |
| `createElement` with a long name, 300 000 times | 292 ms | 315 ms | 77 ns more a call |
| `setAttributeNS`, 200 000 times | 130 ms | 147 ms | 85 ns more a call |
| `createDocumentType`, 100 000 times | 72 ms | 74 ms | 25 ns more a call |
| `querySelectorAll` with four `:nth-child` kinds, 50 times | 259 ms | 303 ms | 17 % more |
| `matches(':first-child')`, 200 000 times | 93 ms | 97 ms | 22 ns more a call |
| Building the page, laying it out, restyling it 20 times | | | no difference beyond what runs differ by |

The names are checked twice with the rules on (the XML check, then today's), and each
match of a child-position selector looks for the element's parent once more. Neither
shows outside a loop made to show it: Wikipedia, GitHub, MDN and DuckDuckGo render
the same pixels with the rules on and off, in the same time.
