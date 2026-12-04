# Design note: SVG gradients

Status: implemented, unreleased (after the clip-path work; version unchanged). Written against `core/src/svg/` and `core/src/lib.rs`. The owner approved vendoring the Arlington shading, pattern and function models for it ("Approve vendoring"); the other points below follow the conservative choice and are listed under "Decisions".
Roadmap item: the first follow-up of P1 "SVG support" (see `docs/design/svg.md`, "Risks": a real-world SVG is refused for its gradients).

## Problem

`fill="url(#g)"` and `stroke="url(#g)"` are refused with "paint servers are not supported", so most charts, logos and icons that use a gradient cannot be added. Linear and radial gradients are the two paint servers worth having; `pattern` is a different feature.

## Goals

1. `linearGradient` and `radialGradient` with `stop` children are drawn as PDF shadings, for fill and for stroke, as vector output.
2. Anything outside the subset fails at once with `Error::BadSvg` naming the feature and the line (as for the rest of SVG); no silent approximation.
3. A document without a gradient is byte-identical to before (`builtin_golden.rs` holds).
4. No ABI or wrapper change: gradients are part of the SVG text.
5. Hostile input stays bounded (stop count, pattern count, content cap).

## Non-goals (each rejected by name)

- `spreadMethod` other than `pad` (`reflect` and `repeat` need a repeated function).
- `href` / `xlink:href` on a gradient (inheriting stops or attributes from another gradient), `fr` on a radial gradient, a focal point outside the circle (SVG 1.1 would move it onto the circle).
- `stop-opacity` below 1 (needs a soft mask), `currentColor` or `inherit` as a `stop-color`.
- A gradient on `text`, and a `pattern` (still unsupported).
- Colour management: stops are `DeviceRGB`, as all SVG colour.

## Design

### 1. What is accepted

| Element | Accepted |
|---|---|
| `linearGradient` | `x1`, `y1`, `x2`, `y2` (defaults `0%`, `0%`, `100%`, `0%`), `gradientUnits`, `gradientTransform`, `spreadMethod="pad"`, `id`, `stop` children |
| `radialGradient` | `cx`, `cy`, `r` (default `50%`), `fx`, `fy` (default `cx`, `cy`), the same common attributes |
| `stop` | `offset` (a number or a percentage, clamped to 0 to 1 and raised to the previous offset, as SVG says), `stop-color` (a colour; default black), `stop-opacity` (only 1), `style` |

- `gradientUnits` is `objectBoundingBox` (the default) or `userSpaceOnUse`. In bounding-box units a coordinate is a fraction (a number, or a percentage divided by 100); in user-space units it is a user-space length, and a percentage is a fraction of the root viewport (the `viewBox` width for x, its height for y, `sqrt((w² + h²) / 2)` for a radius).
- A gradient may appear anywhere; like `clipPath` and `defs` it is never drawn, only referenced. A gradient with more than 256 stops is an error.
- Special cases follow SVG 1.1: no stops means the paint is `none`; one stop, a linear gradient whose two points coincide and a radial gradient with `r="0"` are the last stop's colour as a plain fill; a bounding-box gradient on an element whose box has zero width or height, or a `gradientTransform` that cannot be inverted, paints nothing.
- `fill` and `stroke` take `url(#id)` (quotes allowed). A fallback colour after the reference is an error. A reference to something that is not a gradient, or to no element, is an error.

### 2. The PDF

A gradient paint is a shading pattern. The shading dictionary is written inline in the pattern, and so is the function, so one gradient use is one object:

```
<< /Type /Pattern /PatternType 2 /Matrix [a b c d e f]
   /Shading << /ShadingType 2 /ColorSpace /DeviceRGB /Coords [x1 y1 x2 y2]
               /Function <function> /Extend [true true] >> >>
```

- Axial (`ShadingType 2`) for a linear gradient; radial (`ShadingType 3`) with `/Coords [fx fy 0 cx cy r]` for a radial one. `/Extend [true true]` is SVG's `pad`.
- The function is one `FunctionType 2` for two stops (`C0`, `C1`, `N 1`), or a `FunctionType 3` stitching one `FunctionType 2` per interval, with `Bounds` and `Encode`. PDF needs the bounds strictly increasing, so equal offsets (a hard colour edge) are separated by 0.00001, which cannot be seen.
- **The pattern matrix is relative to the page**, not to the `cm` in force. It is therefore built when the item is written: the box mapping of the block (its `viewBox` mapping and position on the page) times the item's matrix times the bounding-box mapping `[w 0 0 h x y]` (bounding-box units only) times `gradientTransform`. The coordinates in the shading are the gradient's own, as written in the SVG.
- The bounding box is the exact box of the path, taking the extrema of the Bézier curves, without the stroke (SVG).
- The content stream selects it with `/Pattern cs /P1 scn` for a fill and `/Pattern CS /P1 SCN` for a stroke, inside the item's `q`/`Q`. Opacity still comes from the `ExtGState` (`ca` and `CA` apply to a shading pattern).
- **Resources and numbering.** A page's `/Resources` gains `/Pattern << /P1 n 0 R >>` listing the patterns it uses; the objects follow the `ExtGState` objects, before the PDF/A output intent and the structure tree, so no id of a document without gradients moves. Identical pattern dictionaries (same gradient, same matrix) are written once. At most 4096 pattern objects per document; more is `TooLarge`. The bytes of every pattern count against `max_content_bytes`.

### 3. Limits

| Bound | Value |
|---|---|
| Stops per gradient | 256 |
| Pattern objects per document | 4096 |
| Content | each pattern's bytes against `max_content_bytes` |
| Numbers | pattern matrix and coordinates finite; a matrix entry keeps six significant digits (as `cm`) |

### 4. Where the code lives

`value.rs`: `Paint::Url`. `build.rs`: gradient elements are read in the first pass (like `clipPath`) into a `GradPaint`; the expansion resolves `url(#id)` into `Fill::Gradient` with the local matrix and the bounding box. `emit.rs`: `Fill`, the pattern dictionary and the `scn`/`SCN` operators. `lib.rs`: the pattern list, the page resources and the objects. `core/tests/arlington/`: the vendored models.

## Testing

- **Unit:** parsing (every attribute and default, percentages, both unit systems, every rejection with its name and line), the stop rules (clamping, monotone offsets, equal offsets, one stop, zero stops), the special cases, bounding boxes (curve extrema), the local matrix.
- **PDF structure:** `qpdf --check`, the content checker, and Arlington on the new models (`PatternMap`, `PatternType2`, `ShadingType2`, `ShadingType3`, `FunctionType2`, `FunctionType3` and the small arrays they link to), vendored unmodified from commit `cdc485e` with approval.
- **Pixels (Ghostscript):** a linear gradient's end colours and its midpoint; a radial gradient's centre and edge; `userSpaceOnUse` against `objectBoundingBox` on the same shape; `gradientTransform`; a transformed element (the pattern follows it); a stroke gradient; a hard edge; the gradient inside a block at a non-zero position (the pattern matrix is page-relative); opacity on a gradient fill.
- **Limits and hostile input:** 257 stops, 4097 patterns, a small `max_content_bytes`, huge and NaN coordinates, a `gradientTransform` that overflows.
- **Compatibility:** PDF/A and PDF/UA documents that hold a gradient render and validate; a document with no gradient is byte-identical.
- **Fuzz:** the SVG generator in `fuzz.rs` emits gradients, with and without stops.

## Decisions

1. **One object per use, shading and function inline.** Simple, deduplicated by text, and the pattern matrix differs per use anyway. Rejected: a shared shading object per gradient (more objects and bookkeeping for no saving in the common case).
2. **Strict subset.** `spreadMethod` other than `pad`, `href` inheritance, `stop-opacity` and a focal point outside the circle are errors, as every unsupported SVG feature is. They are the first follow-ups; `href` inheritance is the one Inkscape output needs most.
3. **Stops are `DeviceRGB`.** As all SVG colour.
4. **Vendored models** (owner approved): `PatternMap`, `PatternType2`, `ShadingType2`, `ShadingType3`, `FunctionType2`, `FunctionType3`, `ArrayOfFunctions`, `ArrayOf_2Numbers`, `ArrayOf_4Numbers`, `ArrayOf_6Numbers`, `ArrayOf_2Booleans`; unmodified, listed in `SOURCE.txt`.
5. **No ABI or wrapper change, and no version bump** by this work; the number is chosen at release.
