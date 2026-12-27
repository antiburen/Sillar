# sillar-webapi-sanitizer

The HTML Sanitizer API for scripts: `Sanitizer`, `setHTML`, `Document.parseHTML` and the `sanitizer` option of
`setHTMLUnsafe` and `Document.parseHTMLUnsafe`. Markup is parsed apart, cleaned as a tree and only then inserted, so
nothing in it runs or loads before the cleaning and there is no second parse that could read it differently.
The `sillar-webapi` facade adds its members to the interfaces.

## Allowed dependencies
`sillar-dom`, `sillar-html`, `sillar-js`, `sillar-url`, `sillar-webapi-core`.
