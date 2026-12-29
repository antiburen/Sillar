# Headless mode and MCP server

Sillar can run without a window: to capture or dump one page from the command line, or as an
[MCP](https://modelcontextprotocol.io) server that lets a model drive the browser. It is the same browser, with the
same isolated processes; no window is shown, nothing takes the keyboard focus and no sound is played.

It works on Windows and on Linux, where it needs no display server.

## One page from the command line

```
sillar --headless [options] URL
```

| Option | Effect |
|---|---|
| `--screenshot[=file.png]` | PNG of the viewport |
| `--print-to-pdf[=file.pdf]` | the page as PDF |
| `--dump-dom` | the DOM as HTML on standard output |
| `--dump-text` | the visible text on standard output |
| `--window-size=width,height` | viewport, `1280,720` by default, up to 4096 per side |
| `--timeout=ms` | longest wait for the load, `30000` by default |
| `--lang=en\|es` | browser language |

The page is taken once it has loaded and there have been no requests or DOM changes for a moment (a page that never
stops changing is taken 3 seconds after it loads). Exit code: `0` done, `1` the page could not be loaded or an output
could not be written (the reason goes to standard error), `2` bad arguments.

`sillar.exe` is a windowed program: its output works through pipes and redirections. Typed at an interactive prompt,
the shell does not wait for it, so pipe it (`sillar --headless --dump-text URL | more`) or use `start /wait`.

## MCP server

```
sillar mcp [--window-size=width,height] [--timeout=ms] [--lang=en|es] [--allow-files]
```

JSON-RPC 2.0 on standard input and output, one message per line; protocol versions `2024-11-05` to `2025-06-18`.
It opens no network port. The session ends when standard input is closed.

Register it in an MCP client with the path of the program and the argument `mcp`. Most clients take it as:

```json
{ "mcpServers": { "sillar": { "command": "C:\\path\\to\\sillar.exe", "args": ["mcp"] } } }
```

| Tool | What it does |
|---|---|
| `navigate` | open a URL and wait for the page to settle |
| `snapshot` | the page as a text tree, with a reference (`e12`) for each element that can be acted on |
| `read_page` | the readable content as Markdown |
| `click`, `type`, `press_key` | mouse and keyboard, through the same input path as a person's |
| `select_option`, `scroll`, `wait_for` | choose in a `<select>`, scroll, wait for text or time |
| `screenshot` | PNG of the viewport |
| `evaluate` | run JavaScript in the page; a promise is awaited |
| `console_messages` | console of the current tab since the last call |
| `back`, `forward`, `tabs` | history and tabs |

References are only good until the page changes: take a new `snapshot` after acting.

## Security

- **A new, empty profile** in the temporary folder, deleted on exit. Your profile, cookies and passwords are never
  read or written. It does not hand addresses to a Sillar that is already open, does not register anything and does
  not look for updates.
- **Everything a page asks for is denied**: location, camera, microphone, notifications and the rest; dialogs
  (`alert`, `confirm`, `prompt`, sign-in) are dismissed and reported in the next result; file pickers return nothing;
  **nothing is downloaded**.
- **Addresses**: `http`, `https`, `about:blank` and `data:`. `file:` only with `--allow-files` in `mcp`; in
  `--headless` the address is the one you type, so it is allowed. Text that is not an address is never sent to a
  search engine.
- `snapshot`, `read_page` and `evaluate` run inside the page: a hostile page can lie in what they return, but only
  about itself, never about another tab.
- **What a page writes is untrusted.** It reaches the model as text inside a tool result and cannot forge protocol
  messages, but it can contain instructions aimed at the model (prompt injection). Treat results as data, and do not
  give a model that browses the web more access than you would give the pages it visits.
- The pages are loaded from your machine and your network: a page, or a model following its instructions, can reach
  servers on `localhost` and on your local network as far as the browser's usual rules let it.

## Limits

- One message from the client: 1 MiB. Text in one result: 100,000 characters (cut, with a note). Screenshot: 8 MiB.
  Open tabs: 16. A script or a tool wait: up to 20 s for scripts, 120 s for `wait_for`.
- No GPU process: WebGL is not available.
- `snapshot`, `read_page` and `evaluate` see the top document and frames of the same origin, not the content of
  frames from other origins. Documents that run no scripts (`data:` addresses, the built-in PDF viewer, images,
  sandboxed pages) can be captured but not read.
- `select_option` sets the value from the page, so its events are not marked as trusted.
- One command at a time: a request that arrives while a tool is running waits for it.
