# sillar-webapi-view-transition

`document.startViewTransition()` and `ViewTransition` for same-document transitions. The phases live in
`view_transition.js`, which runs on first use; capturing and painting belong to the engine, reached
through the host. The `sillar-webapi` facade registers it and hands it the engine's answers.

## Allowed dependencies
`sillar-js`, `sillar-webapi-core`, `sillar-webapi-host`.
