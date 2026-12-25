# rsm-webapi-view-transition

`document.startViewTransition()` and `ViewTransition` for same-document transitions. The phases live in
`view_transition.js`, which runs on first use; capturing and painting belong to the engine, reached
through the host. The `rsm-webapi` facade registers it and hands it the engine's answers.

## Allowed dependencies
`rsm-js`, `rsm-webapi-core`, `rsm-webapi-host`.
