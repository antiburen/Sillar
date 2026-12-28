# sillar-corners

The geometry of `corner-shape` (css-borders-4): the superellipse and its interpolation, the contour of a box and its
inner and outer offsets (3.9.4), and how much opposite concave corners are scaled down (3.9.5). No DOM, styles or
painting, so that style, layout, painting and the browser (which clips and hit-tests frames) share one shape.

## Allowed dependencies
None.

## Public interface
`Corners`, `Contour`, `scale_factor`, `is_round`, `half_corner`, `from_half_corner`, `interpolate`.

## Security invariants
- Takes any float, also from a hostile renderer: no panics, finite output, and a fixed bound of points per corner.

## How to test
`cargo test -p sillar-corners`.

## Key files
`src/lib.rs`.
