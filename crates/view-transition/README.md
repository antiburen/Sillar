# sillar-view-transition

Same-document view transitions (CSS View Transitions) without scripts or painting: which elements a
transition captures, which paint items belong to each, the user agent style sheet that animates the
pseudo-element tree, how that tree is composed and which step is due at each frame.
The engine paints; `sillar-css` computes the styles of
`::view-transition*`.

## Allowed dependencies
`sillar-css-syntax`, `sillar-css`, `sillar-dom`, `sillar-gfx`, `sillar-layout`, `sillar-webapi-host`.
