# Configuration

Tersh runs without a configuration file. CLI options and environment variables
affect the current process; presentation presets do not write user settings.

## Presentation

| Option | Values / effect |
| --- | --- |
| `--ui-profile desktop` | Full hints, rounded borders, Unicode trends, activity animation |
| `--ui-profile mobile` | Compact hints, ASCII, no animation |
| `--ui-profile ssh` | Adaptive hints, ASCII, no animation |
| `--theme` / `TERSH_THEME` | `btop`, `aurora`, `contrast`, `mono` |
| `TERSH_BORDER` | `ascii` (default), `rounded`, `thick` |
| `TERSH_FOOTER` | `auto` (default), `compact`, `full` |
| `TERSH_GLYPHS` | `ascii` (default), `unicode` |
| `--no-motion` / `TERSH_MOTION=off` | Disable probe activity animation |
| `TERSH_CLIPBOARD=off` | Disable OSC52 terminal clipboard writes |
| `NO_COLOR` / `TERSH_COLOR=off` | Disable colors |

In a local Ghostty session, Tersh defaults to rounded borders and Unicode graph
cells. Set `TERSH_BORDER` or `TERSH_GLYPHS` to override either default.
A preset overrides the corresponding environment variables. Explicit `--theme`
and `--no-motion` apply afterwards; no-color settings remain respected. Motion
is limited to active probes at at most four frames/second. Graph history comes
from completed probes, not an extra collector.

### Ghostty 1.4.0

Ghostty 1.4.0 on macOS is a compatibility target for the file workbench and
cluster dashboard. The default btop theme gives panel borders, device outlines
and graph traces distinct foreground colors on the terminal background.
Resource meters have a segmented fill and a dotted track. Percentages and
missing values (`--`) remain visible in monochrome. The topology draws its
nodes, links and activity markers with text cells. Resize the window or change the font size
to switch between the wide diagram and compact outline.

For UI changes, verify the default local presentation and the ASCII SSH preset
in Ghostty. Check that selecting a device, opening a dialog and returning to
the list preserve focus, and that resizing keeps the selected item visible.

## Keys

Lookup order:

1. `--keymap FILE`
2. `TERSH_KEYMAP`
3. `$XDG_CONFIG_HOME/tersh/keymap.json`, or `~/.config/tersh/keymap.json`
4. Built-in defaults if the default file is absent

An explicitly selected missing/invalid file is an error. Files must be regular,
UTF-8 JSON, at most 64 KiB, and not a final-component symlink.

```sh
tersh --dump-keymap > keymap.json
tersh --keymap keymap.json
tersh --keymap keymap.json --c
```

`--dump-keymap` prints the complete effective map and exits without starting the
TUI. Partial maps override only the named actions. Each array replaces that
action's previous bindings; `[]` removes its shortcuts, while the action may
remain available through its menu.

```json
{
  "files": { "copy": ["Ctrl+y"], "open_jobs": ["F5", "J"] },
  "actions": { "down": ["Down", "Tab", "Ctrl+n"] }
}
```

Supported keys include characters, `F1`–`F24`, `Enter`, `Esc`, `Space`, `Tab`,
`BackTab`, `Backspace`, arrows, `Home`, `End`, `PageUp`, `PageDown`, plus
`Ctrl+`, `Alt+`, `Shift+` and `Super+` modifiers. Space-separated sequences such
as `g g` form chords of up to four keys. Terminal clients may intercept some
combinations; keep a simple alternative on mobile keyboards.

| Context | Used in |
| --- | --- |
| `files` | Normal browsing |
| `preview` | Fullscreen preview |
| `input` | File prompts and confirmations |
| `help` | Scrollable binding help |
| `actions` | Searchable action picker |
| `cluster` | Host list |
| `cluster_detail` | Expanded host detail and hardware manager |
| `cluster_filter` | Host filter input |
| `cluster_topology` | Expanded SSH topology |
| `trash` | Recovery list |
| `jobs` | File-job progress/results |
| `places` | Searchable recent and pinned directories |
| `log` | Bounded log tail/follow, pause and search |

Unknown contexts/actions, duplicate JSON fields, duplicate keys and ambiguous
chord prefixes are rejected. For example, `g` and `g g` cannot coexist as
separate actions in the same context. Modal contexts must retain a cancellation
key. **Ctrl+C is reserved**; during a file job it cancels and waits for cleanup
before exit. Failed printable chords replay their text in input contexts.

### Editing file-workbench fields

The following `input` bindings work in file filters, paths, renaming, confirmations and preview searches.

| Keys | Action IDs | Effect |
| --- | --- | --- |
| Left, Right | `cursor_left`, `cursor_right` | Move one grapheme |
| Home, End | `line_start`, `line_end` | Move to the start or end |
| Delete | `delete_forward` | Delete the grapheme after the caret |
| Ctrl+U | `clear_before_cursor` | Remove everything to the left |

Existing explicit bindings and chord prefixes take priority over new implicit editing defaults. Conflicting explicit bindings are still rejected.

## Host inventory

For shared inventories, observer binding, deployment and update checks, see
the [fleet guide](shared-fleet.md). Use `tersh --c --list-hosts` to inspect the
effective source and device roles on the current machine.

Lookup order: `--cluster-config FILE`, `TERSH_SERVERS_JSON`, `./ssh/servers.json`,
then `~/.config/tersh/servers.json`. If no inventory exists, the dashboard uses
a local-host fallback. See [examples/servers.json](../examples/servers.json).

The host records are `main_machine`, `jump_host` and `servers`. A shared
copy may also specify `local_alias` or `observer_only: true`. A server accepts `alias`, `campus_ip` (hostname or IP), `ssh_user`,
`proxy_jump`, `role`, and `workdir`. A jump host accepts `device_name` or
`tailscale_ip` for its address. `directory` and `tersh_dir` are accepted aliases
for `workdir`. A server's `proxy_jump` must identify the configured jump host.

Aliases must be unique; unknown fields and invalid SSH values are rejected.
Use existing SSH credentials and trusted host keys. `t` requires Tersh on the
selected remote host, and `workdir` controls where that workbench starts.

Filters affect visible hosts only. `r` refreshes the configured inventory;
automatic probing remains capped and rotated. No history is written to disk.

Press `H` for the [hardware manager](hardware-manager.md). The `open_hardware`
action is available in `cluster` and `cluster_detail`; override both contexts
to use the same custom shortcut in the host list, detail and hardware views.
Hardware readings use the same inventory, refresh, pause and SSH trust settings.

## File-operation boundaries

Only one mutation job runs at a time. Directory listing and preview loading
use bounded background readers in the interactive runtime. A newer queued read
supersedes an older one; stale results cannot replace the current directory or
preview. Returning to a parent restores the departed child, and a failed path
input stays editable. Cancellation is cooperative and preserves completed work;
permanent deletion cannot be undone. Replacing existing directories is refused.

Transfers of 64 or more top-level items check
destinations in the background. While `Checking destination` is visible,
the source rows remain visible and the displayed cancel key stops the check
without starting a writer. The default bindings include Esc and Ctrl+G.
Once the copy or move starts, Ctrl+X requests cooperative cancellation.

On Unix, the workbench retains file identity from the directory listing.
If a source changed or was replaced, press `r`, inspect it again and renew
the selection or copy buffer. A changed destination requires a fresh choice.
Copy replacement applies only to the conflicts that were reviewed. A late
arrival cannot inherit an earlier replacement decision. These checks do
not make a whole batch atomic or lock out other filesystem writers.

A copy cannot replace itself or, on Unix, a hard link to the same file.
During a recursive copy, Tersh records the names and identities of the
objects it creates for the current top-level item. If the copy is cancelled
or fails, cleanup only targets those entries. Files added by another writer
may leave a partial directory to inspect. The temporary record grows with
the number of entries in that directory and is released between items.

Trash receipts belong to the work root selected at startup. Restore validates
the receipt, stored object and original parent, then performs a no-clobber
same-filesystem rename. Malformed records are reported and excluded. Receipts
use filesystem permissions and identity checks; they are not cryptographic
protection against their OS owner. Legacy trash and non-UTF-8 original paths
are not silently assigned invented recovery metadata.

## Locations

`b` opens recent and pinned locations; `B` pins/unpins the current work directory.
Type to filter, use arrows/Tab and Enter to open. In the locations view, Ctrl+B
toggles a pin, Ctrl+D forgets the selected saved record, and Ctrl+L clears recent
records for the highlighted place's host while retaining pins (`--c`), or the current host in the file workbench. In `--c`, `B` pins the configured work directory. These actions change location metadata, never the
directory itself. Failed navigation retains the selection and explains the error.

The file workbench lists locations for its current host identity. `--c` can search
saved host/path pairs and configured `workdir` entries. Saved remote locations
must still match the current alias, SSH target, resolved jump target and host
kind before they can launch. Remote histories stay on their host; no history
sync or additional SSH discovery runs in the background.

State is limited to 128 entries, 64 pins and 64 KiB:

- `TERSH_PLACES=off` disables history and pins.
- `TERSH_PLACES_FILE` selects a state file.
- Otherwise use `$XDG_STATE_HOME/tersh/places.json` or
  `~/.local/state/tersh/places.json`.

State files are private and written atomically. A kernel lock protects saves;
an existing lock sidecar is normal. A concurrent state change is reported rather
than overwritten; reopen the view/application as directed to reload it. Invalid
or symbolic-link state files are not replaced. Saved paths must be absolute UTF-8.

The interactive file workbench saves ordinary visits
after 250 ms of inactivity, with a deadline of one second from the first
pending visit. Opening locations, editing pins, forgetting or clearing places,
and a normal exit flush pending changes. An abrupt termination may lose the
latest unsaved visits. Cluster launches still record visits immediately.

## Recent task results

`J` opens the active task and the latest 20 results from this session. Use `[`/`]`
for newer/older results, `f` for failed/remaining items, `r` to propose a retry,
and `e` to export the selected result as JSON to a new file.

History has a 1 MiB retained-data budget and 64 KiB per entry. Full outcome counts
remain available when details are omitted; the view and export state the omitted
counts. Retrying includes failed and remaining items only, clears previous
overwrite/skip decisions, and revalidates the sources and destination through
the normal confirmation path. If retry paths were omitted, retry is refused
rather than silently operating on a subset. Export never overwrites an existing
file. General task history is in-memory; persistent trash recovery remains separate.

Progress distinguishes processed top-level items from bytes copied. The displayed
mean rate is an estimate based on elapsed task time; no ETA is invented when a
total byte count is unknown. Cancelling preserves already completed operations.

## Logs and structured previews

`L` opens a bounded log tail on the focused regular file. Space pauses/resumes;
scrolling or `/` search pauses following so the reading position stays stable.
`n`/`N` move between matches. Escape closes the log view. Each background read
fetches at most 64 KiB. The retained buffer is
at most 2,000 lines / 256 KiB; older data and truncated lines are identified.

Quiet local files on macOS use file notifications
and a path recheck every two seconds. Continuous writes, remote volumes,
unsupported systems and unavailable notifications use the 250 ms follow
interval. Pausing releases the active watch and stops automatic reads.

The reader reports observed file rotation, shortening and read errors. A file
that is truncated and regrows past the old offset entirely between two polls may
not be recognized as rotated. Pausing stops further automatic scheduling and freezes the displayed buffer; an already in-flight read may finish.
Symbolic links and special files are refused for following.

`f` switches raw/structured preview for JSON, CSV and unified diff. JSON formatting
preserves original numeric tokens, duplicate fields, order and string escapes.
CSV supports quoted commas/newlines. Structured input/output is capped at
256 KiB, 2,000 lines and 512 display columns; CSV is limited to 32 columns.
Invalid or oversized input has an explicit bounded raw fallback. These are data
limits, not a claim about peak process memory. No external renderer is launched.

## SSH topology

The overview draws the inventory's SSH routes alongside the host table when
space permits. Press `m` at any width to expand the map. The local session is
the origin. Each server with `proxy_jump` sits under its configured jump host.
Additional hops configured outside the Tersh inventory are outside this diagram.

Use `↑` / `↓` or `k` / `j` to select devices in tree order. `←` selects the
visible parent and `→` the first visible child. `Enter` opens the selected
device's detail. `Esc` goes back. In the expanded map `R` refreshes one device
and `r` refreshes all. Filtering keeps the ancestor path visible.
From the overview, topology, detail or hardware page, `1` opens the host overview,
`2` opens the topology with trends, and `3` opens the topology with full-width
usage meters for the selected device. These keys preserve the selected host.
Press `m` from the overview to open the trends layout. Inside the topology,
`Tab` switches between the two layouts, including before the first observation.
The drawing adapts to the terminal size.

Press `/` and type a configured alias, address or role to filter by name.
An exact alias takes focus. Use the arrow keys to choose among matches and
`Enter` to apply; `Esc` restores the previous filter and selection.
`Backspace` in a host view clears filters while keeping the selected device in
view. Digits remain searchable text inside the filter and action picker.

The moving dot marks a probe in progress. The state beside each device comes
from that device's snapshot. `--no-motion` keeps the status text and stationary
links. Resource meters and trends follow the selected device. Missing readings
display as `--`.

## Host attention and refresh

In `--c`, `a` toggles hosts needing attention, `E` opens the latest 100 state
changes, and `P` pauses automatic refresh. Manual refresh remains available.
`TERSH_DISK_WARN` sets the used-storage warning threshold (0–100, default 90).
Unknown, old and failed observations remain distinguishable from fresh success.

Refreshing retains the last valid values with a separate checking/error state
and data age. Normal refresh scheduling is per host; repeated failure backs off
to 30/60/120 seconds. Existing concurrency and connection-time budgets remain
bounded. Closing the dashboard cancels active probes and reaps their workers.
Attention filters and charts reuse existing snapshots and never add collectors.

Observations are equally spaced from oldest to newest. On Unicode terminals,
brighter stems mark the measurements and the filled trace connects adjacent
valid samples. ASCII terminals use text symbols for the same trace. The
number above the chart is the actual sample count. A failed probe leaves a
gap between valid runs. The latest reading and vertical scale appear at
the right. Memory and disk use a fixed 0–100% scale. Wide charts adapt their
load and probe-duration scales to the visible observations. Load is the
one-minute load average. Probe duration includes connection and collection.

## Interface behavior

`I` toggles the wide-screen inspector. Directory sizes are shown as unscanned
rather than presenting directory metadata as recursive storage use. At 40 columns,
primary actions and the action menu retain priority, including custom keybindings.
Press `/` to filter in place while reading the file or host list. In the file
list, `PageUp` and `PageDown` move by the current viewport height.
Press `o` for the action menu. Search by name, shortcut or task keyword.
An exact shortcut match respects case, so `s` and `S` can select different
actions. Use `Home` or `End` to jump to the first or last match. The selected
row shows the effective binding and explains any unavailable action.
Pending chord hints follow the effective keymap. Existing no-color, ASCII and
no-motion presets continue to work without font extensions or idle animation.

### Filtering, preview and action targets

File filtering operates on the loaded snapshot. Press Enter to accept, or Esc to restore the previous query, marks and focus. In normal browsing, Esc clears marks first and then a committed filter. Press `r` to read directory changes. Sorting retains the focused file. AGE shows elapsed time since modification at draw time.

At 80 columns the side pane shows a bounded preview. Directory samples list up to 48 direct children on macOS and Linux, respect hidden-file visibility and do not open those children. Narrow windows wait for an explicit preview. Fullscreen paging counts wrapped rows. When a log search interrupts the initial read, the first snapshot arrives before automatic following pauses.

In the action picker, try `copy path` or `path copy`. Every word must match. A change of target during refresh can disable affected actions until you reopen the menu.
