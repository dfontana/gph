# gph

`gph` is a small, Kitty-native Mermaid previewer. It uses
[merman](https://github.com/Latias94/merman) for parsing, layout, SVG, and PNG
rendering, watches source files for changes, shows a live Kitty image preview, and
renders SVG, PNG, JPEG, and PDF files. Every output uses a Rosé Pine Dawn
[merman host theme profile](https://github.com/Latias94/merman/blob/main/crates/merman/examples/example_12_host_theme_profile.rs),
not custom CSS; their page backgrounds remain transparent for preview and exported images.

There is no custom diagram language in the CLI, manual node positioning, mouse
interaction, or browser/Node runtime. Mermaid decides all layout. The binary
also contains an experimental, rendering-independent `mml` module for a possible
future shorthand filetype.

## Install

Install with [mise](https://mise.jdx.dev/) from the GitHub releases:

```sh
mise use -g github:dfontana/gph@latest
mise exec -- gph --version
```

Prebuilt archives are available for Linux x86-64 and ARM64 (GNU libc) and macOS
on Apple Silicon. Replace `latest` with a version such as `0.3.2` to pin it.

Or build from a source checkout with Rust 1.100 or newer:

```sh
cargo install --locked --path .
```

Live previews require Kitty; file exports do not.

## Watch with a live preview

```sh
gph watch diagram.mmd
```

Run the watcher in its own terminal pane and edit the Mermaid file with any editor.
`gph` uses native file-system notifications and debounces a burst of save events
before rerendering. The preview starts below the command's existing terminal
output and grows downward when its pane is resized; it never enters the alternate
screen. Invalid Mermaid leaves the
last valid preview visible and reports the error in the preview border. Press
`+` to zoom in, `-` to zoom out, and `0` to return to a comfortably padded pane fit; the current
magnification shows in the status line. While zoomed in, click and drag with the
mouse to pan around the diagram. Press `Ctrl-C` or `Ctrl-Q` to quit.

## Preview unsaved Helix buffers

In a Kitty pane, start the preview daemon before opening Helix. LSP preview
support is Unix-only because it uses Unix-domain sockets. A single daemon per
user serves every workspace, so you can start it from any directory and connect
from anywhere in the same user session. `gph lsp` stores its socket in a
per-user runtime directory (`XDG_RUNTIME_DIR` on Linux, `~/Library/Caches` on
macOS).

```sh
gph lsp
```

Then add this once to Helix's `languages.toml` (alongside `merman-lsp`):

```toml
[language-server.gph-preview]
command = "gph"
args = ["lsp-connect"]

[[language]]
name = "mermaid"
language-servers = ["merman-lsp", "gph-preview"]
```

Helix starts `gph lsp-connect` automatically for each Mermaid buffer; it bridges
Helix's standard input/output to the shared daemon socket. The daemon shows the
most recently changed open document across every connected workspace and uses only the full unsaved text supplied
by LSP `didOpen` and `didChange` notifications—it never reads the buffer from
disk. Closing a buffer returns the preview to the next most recent open
document, and renders debounce briefly after the final edit. `gph` advertises
LSP full text synchronization (`openClose` and `change = 1`) only, so
`merman-lsp` remains the diagnostics provider. `+`/`-` zoom the preview and `0`
returns it to a comfortably padded pane fit, and click-and-drag pans a zoomed diagram, matching
`gph watch`. In the LSP daemon, `e` atomically exports the active unsaved document in its launch
directory; invalid output leaves existing output untouched. Quit the Kitty preview pane with
`Ctrl-Q` or `Ctrl-C`; the socket is removed and a later Helix connection reports
that `gph lsp` needs to be started again.

## Render files or the active terminal

```sh
gph render diagram.mmd -o diagram.svg
gph render diagram.mmd -o diagram.png
printf 'flowchart TD\nA --> B\n' | gph render - -o diagram.pdf
printf 'flowchart TD\nA --> B\n' | gph render
```

Omit `--out` to open the same full-screen interactive Kitty viewer used by
`gph lsp`; press `Ctrl-Q` or `Ctrl-C` to exit. The input positional argument
defaults to `-`, so piped Mermaid can be rendered without an extra argument; a
file can also be displayed with `gph render diagram.mmd`. The format is inferred
from the `.svg`, `.png`, `.jpg`/`.jpeg`, or `.pdf` destination extension, or set
explicitly with `--format`. PNG and JPEG file exports default to a 3x (300%) pixel
scale for sharper output; pass `--scale 1` for the previous 1x dimensions, or
another finite positive factor. `--scale` applies only to PNG and JPEG files,
while SVG and PDF remain vector exports. Failed rendering never writes the output.

SVG exports have an explicitly transparent root. A viewer may still show a white,
checkerboard, or other canvas behind the SVG; that is the viewer's canvas, not a
background painted into the exported diagram.

`gph export` remains an alias for `gph render`.

## Scope

- Kitty graphics protocol only; no Sixel, iTerm, or text fallback.
- The CLI accepts Mermaid source only; it has no MML filetype or DSL-conversion
  subcommand.
- Node locations are always generated by Mermaid/merman.

## Cutting a release

[The release workflow](.github/workflows/release.yml) runs locked tests and
builds natively on Linux x86-64 (`ubuntu-24.04`), Linux ARM64
(`ubuntu-24.04-arm`), and Apple Silicon (`macos-15`). Pull requests and manual
runs produce workflow artifacts only; they cannot publish a release.

1. Update `version` in `Cargo.toml` and regenerate `Cargo.lock`. Review and
   land both files, then confirm the native build matrix passed.
2. When ready to release, the repository owner pushes a new lightweight
   `vMAJOR.MINOR.PATCH` tag pointing at the reviewed commit and matching the Cargo
   version. Do not move the tag or create the GitHub release yourself.
3. Watch the workflow run for that tag. After all three builds pass, the
   publisher validates the tag and archives, creates a draft, and publishes
   only once the complete asset set is uploaded:
   - `gph-x86_64-unknown-linux-gnu.tar.gz`
   - `gph-aarch64-unknown-linux-gnu.tar.gz`
   - `gph-aarch64-apple-darwin.tar.gz`
4. Confirm the release is public and install the tagged version with mise on
   the supported platforms. Check `gph --version` and export a diagram with
   `gph render example.mmd -o example.svg`.

If publishing fails after draft creation, inspect the draft and workflow logs.
The workflow will not resume or overwrite an existing draft or release. Only
remove an unpublished draft once you have confirmed it belongs to the failed
run and reviewed the cause; then rerun the failed job. Leave the tag and any
published release intact.

## Experimental MML syntax

The internal `src/mml` module is a rendering-independent, Lisp-like DSL for a
deliberately small Mermaid flowchart subset. It provides parsing plus MML ↔
Mermaid conversion without using any rendering code. MML-to-Mermaid is supported
for every valid MML graph.
Mermaid-to-MML is intentionally strict: it succeeds only for the subset MML can
represent and rejects unknown or lossy Mermaid syntax instead of silently
skipping it.

An MML document contains one graph expression:

```lisp
(graph DIRECTION STMT...)
```

| Direction | Meaning |
| --- | --- |
| `lr` | Left → Right |
| `rl` | Right → Left |
| `td` | Top → Down |
| `bt` | Bottom → Top |

### Nodes

```lisp
(ID)                        ; implicit node — usable by edges
(ID "Label")                ; labelled box
(ID "Label" SHAPE)          ; labelled node with a shape
```

A node declaration emits Mermaid only when it has a label. Nodes used only in
edges are implicit.

| Shape | Mermaid form | Appearance |
| --- | --- | --- |
| *(default)* | `id["label"]` | Rectangle |
| `round` | `id("label")` | Rounded rectangle |
| `diamond` | `id{"label"}` | Diamond |
| `stadium` | `id(["label"])` | Stadium / pill |
| `hex` | `id{{"label"}}` | Hexagon |
| `sub` | `id[["label"]]` | Subroutine |

### Edge chains

```lisp
(ARROW ID ID...)            ; chain with no label
(ARROW ID ID... "Label")    ; label applies only to the last hop
```

An edge requires at least two IDs. To keep declarations close to their use, an
edge may use an inline node declaration wherever it accepts an ID:

```lisp
(-> (login "Login" round) (check "Check" diamond))
```

| Arrow | Mermaid output | Appearance |
| --- | --- | --- |
| `->` | `-->` | Solid arrow |
| `-->` | `-.->` | Dotted arrow |
| `=>` | `==>` | Thick arrow |
| `-o` | `--o` | Circle endpoint |
| `-x` | `--x` | Cross endpoint |

### Strings and comments

Strings accept `\"`, `\\`, `\n`, and `\t` escapes. `;` starts a comment that
runs to the end of its line.

```lisp
(graph lr
  ; this whole line is ignored
  (-> start finish "done")) ; so is this suffix
```

### Example

```lisp
(graph lr
  (-> (login "Login" round) (validate "Validate Input" diamond))
  (-> validate (dashboard "Dashboard" stadium) "ok")
  (-> validate (error "Error" round) "fail")
  (--> error login "retry"))
```

This becomes:

```mermaid
flowchart LR
  login("Login")
  validate{"Validate Input"}
  login --> validate
  dashboard(["Dashboard"])
  validate -->|ok| dashboard
  error("Error")
  validate -->|fail| error
  error -.->|retry| login
```
