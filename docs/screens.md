# gp-tui — complete screen and interaction reference

Context for a reader or AI with no prior knowledge of this project.

`gp-tui` (version 0.12.2) is a keyboard-driven terminal UI written in Rust with
`ratatui`/`crossterm`. It is an unofficial front end for Palo Alto
GlobalProtect on Arch Linux. It does **not** implement a VPN: it drives an
already-installed backend and shows its state.

- Backend A: the official proprietary `globalprotect` CLI.
- Backend B: the free `gpauth` + `gpclient` from `globalprotect-openconnect`.
  `gpauth` opens the system browser for SSO/MFA; `gpclient` runs under `sudo`
  to create the tunnel.

The UI is entirely in English. There is no mouse support. The minimum terminal
size is **60×16** columns/rows; 80×24 or larger is recommended. Every screen is
drawn inside an alternate screen buffer and restored on exit.

This document describes: the global frame, every page (Home, Servers, Server
settings, Logs), every overlay/modal including About, all state variants, exact
user-visible copy, key bindings, feedback/notice behaviour, and the CLI/config
surface.

---

## 1. Visual system

Colors (disabled by `NO_COLOR=1`, which maps them all to the terminal default):

| Meaning | Color |
|---|---|
| Primary action, selection, focused editor, active tab | Cyan (with bold) |
| Connected / active server / success | Green |
| In progress (waiting, connecting), warning, "no backend" | Yellow |
| Failure / error text | Red |
| Secondary info, inactive tabs, hints | Gray |
| Captions, "Saved in …" | Dark gray |

Borders are rounded (`╭ ╮ ╰ ╯ ─ │`) with a title embedded in the top border
(e.g. `╭ Home ────╮`). A borderless/full-ASCII mode is used when
`GP_TUI_ASCII=1`, or when `TERM` is `linux` or `dumb`: then borders are plain
`+ - |`, separators are `" | "` instead of `" · "`, and the symbols below switch
to their ASCII column.

State symbols and their meanings:

| State | Unicode | ASCII | Color | Label shown |
|---|---|---|---|---|
| Connected | `●` | `*` | green | `Connected` |
| Waiting for browser | `◐` | `~` | yellow | `Waiting for browser` |
| Waiting for sudo | `◐` | `~` | yellow | `Waiting for sudo` |
| Connecting | `◐` | `~` | yellow | `Connecting` |
| Disconnecting | `◐` | `~` | yellow | `Disconnecting` |
| Disconnected | `○` | `o` | gray | `Disconnected` |
| Error | `✗` | `x` | red | `Error` |
| No backend | `!` | `!` | yellow | `No backend` |
| Unknown/stale | `?` | `?` | gray | `Unknown` |

A small Braille spinner (`⠋⠙⠹…`, ASCII `|/-\`) is shown next to the state
while the app is busy or collecting logs. The text cursor in inline editors is
`█` (ASCII `|`). Overlong strings are truncated with `…` (ASCII `...`).

---

## 2. Global frame

Every page uses the same three-band vertical layout:

1. **Header — 4 rows**, a bordered panel titled
   `gp-tui v0.12.2  GlobalProtect`.
   - Line 1: empty on the Home page (the Home page itself owns the
     prominent state). On all other pages: ` <state symbol> <State label>` in
     the state color, then two spaces and the spinner (or a blank).
   - Line 2: page tabs and help hint:
     ` Home   Servers   Logs    ? help`
     The current tab is rendered as black text on a cyan background with bold
     (e.g. ` Home `). `Servers` is the active tab for both the Servers page and
     the Server settings detail view. `? help` is gray.
2. **Body — remaining rows (minimum 8)**: one of the pages below.
3. **Footer — exactly 1 row**: either a transient notice or context key hints
   (see §9). When hints do not fit, the last visible hint is followed by
   `· … ? more` (ASCII `... ? more`) instead of silently dropping the rest.

If the terminal is smaller than 60×16, the whole screen is replaced by a
single bordered panel titled ` gp-tui ` containing:

```
Terminal too small (WxH).
Minimum: 60x16.
```

Pages reachable with number keys: `1` Home, `2` Servers, `3` Logs. Server
settings is a detail view opened with `e` from Servers (there is no tab for it;
the Servers tab stays highlighted). Navigation keys `Tab`/`Shift+Tab` and
`l`/`h` cycle Home → Servers → Logs → Home; from Server settings, `h` goes back
to Servers and `l` goes on to Logs.

---

## 3. Home page

The Home page shows the connection state, the next action, the active server
and connection details. It has three variants.

### 3.1 Wide layout (body width ≥ 100 columns)

Two bordered panels side by side, left 46% titled ` Home `, right 54% titled
` Details `.

Left panel, top to bottom:

- Blank line when the body has ≥ 20 rows.
- **State block**: ` <symbol> <State label>` in the state color, bold. While
  connected with a known uptime, a dim ` Active for <uptime>` line follows in
  the same color.
- **Action line**: exactly one filled primary button (`[c] Connect` — black
  text on a cyan background, bold) followed by secondary shortcuts in plain
  dim gray text without brackets (`2 servers   r refresh`). Buttons depend on
  the state (table in §3.4).
- **State hint** (only for busy/error/unknown/no-backend states; see §3.4),
  yellow or red, word-wrapped.
- Blank line when roomy.
- `Server: <host>` or `Server: (not set)` (label bold, value plain).
- `Type: Portal Server` when the connection uses portal → gateway mode, or
  `Type: Gateway Server` when it connects directly to a gateway.
- `Gateway: Auto select` in portal mode (the portal discovers the gateway);
  in gateway mode the configured/effective gateway, or `Gateway: (not set)`.
- `Profile: <name>` only if an active server is selected. This label names the
  saved server; the Servers page is the user-facing list.
- Blank line when roomy.
- One dim secondary line for backend diagnostics, e.g.
  `official · pref auto · agent inactive (g)` or
  `gpclient · pref auto · helper gpauth + sudo gpclient`. The backend and
  preference are dim gray; `agent active` is dim too, `agent inactive (g)` is
  yellow, and `(g)` means "press g on Home to start gpa.service".

Right panel (`Details`):

- If an error exists: a red bold line `Problem: <error>` followed by a blank
  line. This is persistent (not a transient notice).
- One line per non-empty detail: `IP: …`, `Gateway: …`, `Gateway IP: …`,
  `Protocol: …`, `Uptime: …`.
- If no details exist: gray `Connect to see IP, gateway and uptime.`, or
  `No connection details yet.` when the state is Connected.
- A dim `Updated <age> ago` line appears only when the last successful status
  snapshot is at least 10 s old (the Unknown state reports the age in its hint
  instead).

### 3.2 Narrow layout (body width < 100)

One full-width panel titled ` Home ` with a single vertical list. Order: state
block, action line, hint (if any), error line `Problem: …` (if any), blank line
(only if body ≥ 18 rows), the server identity lines, the dim backend line,
blank line (if roomy), then detail lines. Lines beyond the available height are
cut from the bottom, so state and action always remain visible.

### 3.3 Setup page (no backend installed)

If neither backend is installed, the Home page is replaced by a panel titled
` Setup ` containing:

```
 ! No GlobalProtect backend installed.

Official client:
  sudo ./installers/arch/gp_install_arch.sh PanGPLinux-*.tgz
Free backend:
  sudo pacman -S globalprotect-openconnect

Portal: <host or (not set)>

[2] Servers   ? help
```

(`!` is the No-backend state symbol; the warning line is yellow bold; the two
commands are cyan. The blank lines only appear when the body has ≥ 18 rows.
An error, if present, is appended as `Problem: …` in red.)

### 3.4 State variants

| State | State block | Action line (one filled primary + dim secondaries) | Extra hint line | Footer hints (120 columns) |
|---|---|---|---|---|
| Disconnected | `○ Disconnected` | `[c] Connect   2 servers   r refresh` | — | `c connect · r refresh · ? all keys · 1/2/3 pages · q quit · a about · y diagnostics · g gpa · Space toggle` |
| Connected | `● Connected` + `Active for <uptime>` | `[d] Disconnect   2 servers   r refresh` | — | same, primary `d disconnect`; no `c connect` |
| Waiting for browser | `◐ Waiting for browser` | `[Esc] Cancel auth   ? help` | `Browser opened. Complete SSO/MFA; this window updates automatically.` | `Esc cancel auth · 3 logs · y diagnostics · ? all keys · a about` |
| Waiting for sudo | `◐ Waiting for sudo` | `⠋ Working…   3 logs   ? help` | `Enter your sudo password in the prompt to start the tunnel.` | `3 logs · ? all keys · q quit · a about` |
| Connecting | `◐ Connecting` | same as waiting for sudo | `Starting the tunnel...` | same |
| Disconnecting | `◐ Disconnecting` | same | `Stopping the tunnel...` | same |
| Error | `✗ Error` | `[c] Retry   3 logs   2 servers` | `Something failed. Check the logs, then retry.` (red) | `c retry · r refresh · ? all keys · 1/2/3 pages · q quit · a about · y diagnostics · g gpa · Space toggle` |
| No backend | `! No backend` | `[2] Servers   ? help` | `Install a client or choose another backend.` | `2 servers · ? all keys · 1/2/3 pages · q quit · a about` (Setup page instead of the normal content) |
| Unknown | `? Unknown` | `[r] Refresh   c connect   2 servers` | `Status unavailable (last update Ns ago). Press r to refresh.`, or `Status is stale (last update Ns ago). Press r to refresh.` once the age reaches 12 s | `r refresh · c connect · ? all keys · 1/2/3 pages · q quit · a about · y diagnostics · g gpa · Space toggle` |

`⠋ Working…` (an ASCII spinner when `GP_TUI_ASCII=1`) is yellow bold and acts
as the action line: connect and disconnect are not offered while an operation
is in flight. `g gpa` is omitted when the active backend is not the official
CLI. Footers above are the full set at 120 columns; at 80 columns they end with
`· … ? more`, and at 60 fewer hints survive.

After a state change the log receives `state: <label>`.

---

## 4. Servers page (`2`)

A single full-width bordered panel titled ` Servers ` (or
` Servers A-B/N ` when the list does not fit, e.g. ` Servers 2-4/9 `).

Contents, top to bottom:

- `Active server: <name>` in green (or `Active server: (none)`), bold label.
- Blank line.
- One row per visible saved server:

  ```
  ›   work                    vpn.iscte-iul.pt                              auto  Portal
    ● home                    (no portal)                          gpclient  Portal
      lab long server name    vpn.example.com                        official  Gateway
  ```

  Columns: a selection prefix (`› ` cyan when selected, two spaces
  otherwise), an active-server marker (`● ` green, or a space), the server
  name (padded; truncated with `…`; cyan+bold when selected, green+bold when
  active but not selected), two spaces, the portal (gray, `(no portal)` when
  empty), and — only when the panel inner width is ≥ 58 columns — two spaces
  plus the server's backend value (`auto`, `official`, `gpclient`). At an
  inner width of ≥ 68 columns a further two spaces plus the type (`Portal` or
  `Gateway`, dark gray) are appended.
- Blank line + red error text if there is an error.

Empty state (no saved servers):

```
No saved servers yet.
Press n to create one, then fill the portal.
```

Key behaviour on this page:

- `j`/`k` or `↑`/`↓`: move the selection (wraps around).
- `Enter`: make the selected server active. Blocked while connected/busy with
  a warning notice `Disconnect before switching servers`; choosing the already
  active server shows `Server '<name>' is already active`.
- `n`: create a server with an auto-generated unique name (e.g.
  `server-2`), save it, jump to Server settings and immediately open the
  Portal editor. Blocked while connected/busy
  (`Disconnect before creating a server`).
- `R`: inline rename. The selected row's name becomes an editable field with a
  block cursor; `Enter` saves, `Esc` cancels; illegal/duplicate names produce a
  warning notice.
- `e`: open Server settings for the selected server; if it is not active, it
  is activated first (subject to the same connected guard).
- `D`: open the Delete server confirmation modal. Refused with
  `At least one server is required` when only one server exists, and blocked
  while the active server is connected/busy.

Footer at 120 columns:
`Enter activate · n/R/D servers · e settings · ? all keys · j/k move/scroll · 1/2/3 pages · q quit · a about`
(truncated to the terminal width; at 100 columns it ends with `· … ? more`).

---

## 5. Server settings page (opened with `e`, page state "Config")

A bordered panel titled ` Server settings — <active server> ` (ASCII:
` Server settings - <active server> `; plain ` Server settings ` when no
active server is set).

The seven fields are grouped visually into sections. The selection moves in
the displayed order; each row keeps its canonical `config_index` value, so
shortcuts and behaviour are unchanged.

Display order and possible values:

**Connection**

1. `Portal:` — portal host, or `(not set)`. (A CLI `--gateway` override never
   changes this row.)
2. `Mode:` — `portal → gateway` (default) or `gateway only`; appended
   ` (CLI override)` when `--portal`/`--gateway` was passed this launch.
3. `Gateway:` — `(not set)`, a host, `<host> (same as portal)` when it falls
   back to the portal host, and/or ` (CLI override)`.
4. `Client OS:` — `Linux`, `Windows` or `Mac` (sent to the free backend).

**Identity**

5. `User (optional):` — username, or `(not set)`.

**Backend**

6. `Backend:` — `<preference> (active: <backend label>)`, e.g.
   `auto (active: gpclient (openconnect))`. Preference is `auto`, `official`
   or `gpclient`.
7. `SSL-only:` — Official backend only: `on`, `off`, `loading...` or
   `unavailable`; for the free backend `n/a (official only)`.

Exactly one row is selected, marked by a cyan bold `› ` prefix; its value is
cyan+bold. The other rows show two spaces and a default-styled value. Labels
are bold and end with `: `. Section headings (`Connection`, `Identity`,
`Backend`) are gray bold.

Headings appear only when the panel has enough rows (inner height ≥ 12).
Section gaps need a little more room. At 60×16 the headings and gaps are
dropped so all seven rows, the selected description and the config path still
fit.

Canonical row indices (used by `config_index` and by the shortcuts) are Portal
0, User 1, Mode 2, Gateway 3, Client OS 4, Backend 5, SSL-only 6. Grouping
changes the navigation order to Portal, Mode, Gateway, Client OS, User,
Backend, SSL-only.

Below the list: a blank line (when it fits), then a one-line gray description
of the selected row, then a dark-gray `Saved in ~/.config/gp-tui/config.toml`,
then a blank line and a red error line if there is an error.

Exact description texts by canonical row index:

| Row | Description |
|---|---|
| 0 Portal | `Portal host, e.g. vpn.example.com (https:// is stripped)` |
| 1 User | `Optional. SSO usually identifies you; leave empty if unsure.` |
| 2 Mode | `m: portal → gateway (default) or gateway only (one SAML).` |
| 3 Gateway | `Gateway host for direct mode; empty uses the portal host.` |
| 4 Client OS | `o: Windows/Mac can be needed when the server hides SAML for Linux.` |
| 5 Backend | `Press b to cycle; availability is checked when a backend is selected.` |
| 6 SSL-only | `Force SSL when IPSec/UDP 4501 is blocked (official backend).` |

Interaction:

- `j`/`k` or `↑`/`↓`: move the selection in the grouped order (wraps at the
  ends).
- `Enter`: edit Portal (row 0), edit User (row 1), toggle Mode (2), edit
  Gateway (3), cycle Client OS (4), cycle Backend (5), toggle SSL-only (6).
  The action follows the selected row, not its position on screen.
- Direct shortcuts: `b` cycles the backend from any page without leaving it;
  `p`/`u` edit the portal/username and jump to this page; `m`/`o` work on this
  page only; `g` edits the gateway here (on Home it starts `gpa.service`).
  Shortcuts that open a row position the selection on that row.
- Inline edit mode: the value is replaced by a single-line editor showing the
  input with a block cursor at the end and a leading `…` when it scrolls.
  `Enter` saves to config (atomically), `Esc` cancels. Portals are normalized
  (`https://` is stripped).
- `Esc` on this page returns to Servers.

Footer at 120 columns:
`Enter edit/cycle · b backend · ? all keys · j/k move/scroll · 1/2/3 pages · q quit · a about · g gateway`
(the full set fits at 120 columns; `g gateway`, `m mode` and `o OS` appear
when they fit).

Side effects are reported as notices: `Backend: <pref>`,
`Connect mode: <label>`, `Client OS: <arg>`, `SSL-only on/off`,
`CLI override updated (not saved)`.

---

## 6. Logs page (`3`)

A full-width bordered panel that shows the in-app event log plus output from the
backend. A thin vertical scrollbar is drawn on the right inside the border
(`↑`/`↓` ends, `│` track, `█` thumb; ASCII `^`/`v`/`|`/`#`).

Title variants:

- ` Logs (following) ` — auto-scrolls to the newest line (default).
- ` Logs (paused) ` — the view is frozen at a fixed anchor; new lines do not
  move it.
- ` Logs — search: <query> ` — a search filter is applied (query truncated to
  fit). If the filter is empty while typing: ` Logs — search `.

Content:

- `(no logs yet)` when the log is empty.
- `(no log lines match "<query>")` in dark gray when a filter matches nothing.
- Otherwise the log lines, oldest at the top, newest at the bottom, each
  prefixed with its receipt time as `HH:MM:SS ` (local time, stamped when the
  TUI receives the line; lines loaded from `gpclient.log` get the load time).
  Wrapping is off by default (`w` toggles it) so each line is one row; when
  on, long lines wrap and scrolling works in rendered rows.

Search mode (`/`): the page opens the Logs tab and adds a one-line prompt at
the bottom of the body:

```
Search: <input>█   N matches
```

The filter updates live while typing: case-insensitive substring match over
all log lines; the log list and match count immediately show the filtered
result. `Enter` applies the filter and resumes following; `Esc` cancels the
prompt (keeping any previously applied filter). With an applied filter,
`Esc` (outside the prompt) clears it.

Keys on this page:

| Key | Effect |
|---|---|
| `j`/`k`, `↑`/`↓` | Scroll one row (scrolling up from follow mode pauses) |
| `PgUp`/`PgDn` | Scroll 20 rows |
| `Ctrl+u`/`Ctrl+d` | Scroll 10 rows (half page) |
| `Home` / `G` / `End` | Jump to start / end |
| `f` | Toggle follow/paused |
| `w` | Toggle line wrap (notice `Log wrap on` / `Log wrap off`) |
| `/` | Search prompt |
| `L` | Load backend logs: `globalprotect collect-log` (official) or the last 40 lines of the `gpclient.log` (free); notice `Logs loaded` |

Title and footer examples:

- Footer at 120 columns: `/ search · L load · ? all keys · f follow · w wrap · Ctrl+d/u · j/k move/scroll · 1/2/3 pages · q quit · a about`
- Log file for the free backend: `~/.cache/gp-tui/gpclient.log`.

---

## 7. Help overlay (`?`)

A full-screen bordered panel titled ` Help ` that clears everything beneath.
On terminals ≥ 70×20 it is inset by a 1-cell margin on all sides; otherwise it
fills the screen.

Content is generated from the keymap, grouped. With a large terminal
(≥ 25 rows and ≥ 76 inner columns) each group gets a bold heading line followed
by a wrapped line of `keys description` items joined by ` · `:

```
Pages
Tab/l next page · Shift+Tab/h previous page · 1 Home · 2 Servers · 3 Logs · j/k move or scroll
Home
c connect · d disconnect · r refresh · Space connect/disconnect · g start gpa (official)
Servers
n new server · R rename server · e settings · D delete server · Enter activate
Settings
b backend · p portal · u user · g gateway · m toggle gateway-direct mode · o client OS · Enter edit/cycle
Logs
/ search · L load · Up scroll up · Down scroll down · G/End end · Home start · PgUp page up · PgDn page down · f follow · w wrap · Ctrl+d/Ctrl+u half-page scroll
Global
? help · a about · q quit · Esc back or cancel · y diagnostics
```

Then:

```
Current: <State> · backend <backend label> · pref <preference>
Backends: official CLI or free gpauth+gpclient
MFA stays in the browser; VPN credentials are not stored.
Esc or ? to close
```

There are three density modes, measured on the help panel's inner area:

- **Detailed** (inner height ≥ 25 and inner width ≥ 76): bold group headings
  followed by the item line, as above.
- **Medium** (not detailed, and inner height ≥ 20 and inner width ≥ 62): no
  headings; each group is a single paragraph prefixed with `Group: `, with
  all of its bindings, followed by the `Current:` and `Backends:` lines.
- **Compact** (inner height < 20 or inner width < 62): same paragraph style
  but only the most important bindings per group, and the `Current:` and
  `Backends:` lines are dropped.

In every mode the last two lines remain: the MFA note and
`Esc or ? to close`. `g start gpa` is omitted when the backend is not the
official CLI, and groups left with no items are skipped.

`?` or `Esc` closes it. While Help is open, all other keys are ignored.

---

## 8. Overlays / modals

All modals clear the area they cover, are centered, and are sized to their
content (never leaving the terminal). Their footer hint line replaces the page
hints. Modals block the normal keymap.

### 8.1 Quit confirmation (`q` or `Ctrl+C`, or a signal while active)

Shown only when a connection/operation is active or logs are being collected;
otherwise the app quits immediately. Panel title ` Quit? `:

```
GlobalProtect is still connected.        ← or "An operation is still running."
                                         ← when not Connected
[d] Disconnect and quit
[q] Quit anyway
[Esc] Stay
```

Footer: `d disconnect and quit · q quit anyway · Esc stay`.
`d` disconnects first (may open the sudo modal, with purpose "Root is needed to
disconnect before quitting."), `q` quits immediately (terminating the tracked
`gpclient` child if any), `Esc` / anything else stays. If the disconnect fails
the app shows `Disconnect failed; not quitting` and stays open. Quit cleanup
has a 90 s timeout (10 s when triggered by a signal).

### 8.2 About (`a`)

Opened with `a` from any page while no modal or inline editor is active. Panel
title ` About `:

```
gp-tui v0.12.2
Unofficial TUI for GlobalProtect on Arch Linux.

Backend: official globalprotect CLI
Preference: auto

MIT License.
https://github.com/MD2SA/gp-arch
Not affiliated with Palo Alto Networks.

[a] / [Esc] / [?] Close
```

The version is bold, the backend line follows the active backend, and the
preference is the saved preference. The repository URL is cyan. There are no
network calls, update checks or licence activation. Footer:
`a, Esc or ? close`. `a`, `Esc` and `?` close it; all other keys are ignored
while it is open.

### 8.3 Delete server confirmation (`D` on Servers)

Panel title ` Delete server? `:

```
Delete server "<name>"?

This only removes the saved configuration.

[y] Delete server
[n] / [Esc] Cancel
```

Footer: `y delete server · n/Esc cancel`. Only `y` deletes (Enter does
nothing, to avoid accidental confirmation); `n` or `Esc` cancels. On success:
notice `Server '<name>' deleted`.

### 8.4 Sudo password prompt

Opened automatically when `sudo -n` needs a password, without leaving the
alternate screen. Panel title ` sudo authentication `. Content:

```
Root is needed to create the VPN tunnel.        ← purpose line, bold
                                                 (or "…tear down the VPN tunnel."
                                                  for disconnect, or "…disconnect
                                                  before quitting." for quit)
Password for <USER>: *******█

[Enter] Authenticate   [Esc] Cancel
Kept in memory only; never saved.
```

- The username comes from `$USER` (truncated to 12 chars; fallback `you`).
- The password is masked with `*` (capped to fit, max 44); the block cursor is
  cyan. Typed characters append; `Backspace` deletes one character.
- While the password is being validated (`inflight`) the line becomes
  `Password for <USER>: <spinner> checking...`, the action line becomes
  `Waiting for sudo...`, errors (if any) appear in red above it, and the footer
  is only `Esc cancel`.
- `Enter` submits, `Esc` cancels. The password lives only in memory and is
  zeroed on drop; it is never written to config or logs.
- Under the modal the Home page already reads `◐ Waiting for sudo` and shows
  the hint `Enter your sudo password in the prompt to start the tunnel.`

### 8.5 Inline editors (Portal / Username / Gateway on Server settings, server rename on Servers)

Not a centered box: the selected value becomes an editable field in place,
with a `…` prefix if the text is wider than the space and a trailing cursor
`█`. Footer: `Enter save · Esc cancel`. Editing keys are plain text input,
`Backspace`, `Enter`, `Esc`; other shortcuts are inactive while editing.

### 8.6 Search prompt (Logs)

See §6. Footer: `Enter apply · Esc cancel`.

---

## 9. Footer, notices and errors

The footer is one line. If a modal is open, it shows that modal's hints.
Otherwise, for 3 seconds after an event it shows a notice; then it falls back
to the page's key hints, truncated at the terminal width. Hints that do not fit
are replaced by a trailing `· … ? more` (ASCII `... ? more`), and the primary
action is ordered first.

Notices have a prefix and color:

| Kind | Prefix | Color | Examples |
|---|---|---|---|
| Success | `✓ ` (ASCII `* `) | green | `Connected`, `Disconnected`, `Logs loaded`, `Config saved`, `Server renamed`, `Server '<name>' is already active`, `Active server: <name>`, `Server '<name>' created`, `Server '<name>' deleted`, `Backend: <pref>`, `Diagnostics: /path` |
| Info | `i ` | cyan | `Cancelling authentication`, `Authentication cancelled`, `Connect mode: <label>`, `Client OS: <arg>`, `Log wrap on/off`, `CLI override updated (not saved)` |
| Warning | `! ` | yellow | `Disconnect before switching servers`, `Disconnect before creating a server`, `Disconnect before deleting the active server`, `At least one server is required`, `Config warning; see logs`, `Authentication timed out`, `Portal cannot be empty`, `Set a portal or a gateway`, `Sudo cancelled` |
| Error | `x ` | red | `Disconnect failed; not quitting`, `Diagnostics failed`, `Config not saved; see logs`, `SSL-only change failed` |

Persistent problems (as opposed to 3-second notices) are stored as an app
error and shown in red in the body of Home (`Problem: …` in the Details panel
or under the state on narrow layouts), Servers and Server settings. Examples:
`gpclient exited with status 2`, `authentication timed out`, backend not
installed (`backend 'official' is not installed`), config save failures.

Startup log lines include the app version, selected backend and preference.

---

## 10. Complete key map

Global (all pages, unless a modal/editor/search prompt is open):

| Key | Action |
|---|---|
| `1` / `2` / `3` | Home / Servers / Logs |
| `Tab`, `l` / `Shift+Tab`, `h` | Next / previous page |
| `?` | Help overlay |
| `a` | About modal (only while no other modal or editor is open) |
| `q`, `Ctrl+C` | Quit (confirmation when active) |
| `Esc` | Back / close / cancel: closes Help/About/modals; cancels browser auth when waiting; clears an applied log search on Logs; Server settings → Servers; Servers → Home; on Home it does nothing (it never quits) |
| `c` | Connect |
| `d` | Disconnect |
| `Space` | Toggle: connect when idle, disconnect when connected (no-op with a "Busy" notice while an operation runs) |
| `r` | Refresh status |
| `y` | Write diagnostics to `~/.cache/gp-tui/diagnostics.txt` (notice with the path) |
| `b` | Cycle backend preference: `auto → official → gpclient → auto` |
| `p` / `u` | Edit portal / username (jumps to Server settings) |
| `/` | Logs search (jumps to Logs) |
| `L` | Load backend logs (jumps to Logs) |

Servers page: `j`/`k` (or arrows) select, `Enter` activate, `n` new,
`R` rename, `e` settings, `D` delete.

Server settings page: `j`/`k` (or arrows) select in the grouped order Portal,
Mode, Gateway, Client OS, User, Backend, SSL-only; `Enter` edits or toggles the
selected row, `b` backend, `p` portal, `u` user, `g` gateway, `m` mode,
`o` client OS. (`g` on the Home page means "start `gpa.service`", official
backend only.)

Logs page: `j`/`k`, arrows, `PgUp`/`PgDn`, `Home`/`End`, `G`, `Ctrl+u`/`Ctrl+d`,
`f` follow, `w` wrap, `/` search, `L` load.

Modals: Quit → `d`/`q`/`Esc`; About → `a`/`Esc`/`?`; Delete → `y`/`n`/`Esc`;
Sudo → text, `Enter`, `Esc`; Help → `?`/`Esc`; Search/editors → text, `Enter`,
`Esc`.

---

## 11. Connection flow (what the user sees in sequence)

Free backend (`gpclient`, the common case):

1. `c` → state `Waiting for browser`. `gpauth` opens the system browser for
   SSO/MFA. Home shows the yellow hint to finish in the browser; footer offers
   `Esc cancel auth`. Authentication times out after 180 s.
2. On success the state becomes `Connecting` (or directly asks for sudo). If
   sudo needs a password, the sudo modal opens (`Waiting for sudo`); on submit
   `sudo -n gpclient connect … --cookie-on-stdin` runs with the password fed on
   stdin.
3. On success: `Connected` (green) with a `Connected` notice and details
   (IP, gateway, gateway IP, protocol, uptime) polled every 2 s while the
   connection is active.
4. `d` → `Disconnecting`, then `Disconnected` with notice. A sudo prompt may
   appear if the sudo timestamp expired ("Root is needed to tear down the VPN
   tunnel.").

Official backend: no sudo; `globalprotect connect --portal …` opens the browser
the same way; `globalprotect show` supplies state/details. `g` starts
`gpa.service` when the agent is inactive.

Home is polled adaptively: every 2 s while a connection is active or changing
(on any page), every 5 s in the non-active states on the Home page, and every
15 s on the other pages. Returning to Home triggers an immediate refresh. State
changes are appended to the log (`state: Connected`, etc.). In gateway mode the
portal step is skipped and only one SAML login happens.

---

## 12. CLI surface (non-TUI)

```
gp-tui [options]
  --status             print status as JSON and exit (scripts)
  --status --waybar    print a Waybar module object instead
  --status --format F  output format: json (default) or waybar
  --gateway [HOST]     force direct-gateway mode for this launch
  --gateway=HOST       same, explicit host
  --portal             force portal → gateway mode for this launch
  --version, --help
```

CLI overrides affect only the current launch, are never saved, and are marked
`(CLI override)` in Server settings.

`--status` JSON keys: `state`, `installed`, `backend`, `profile`, `portal`,
`username`, `connect_mode`, `connect_gateway`, `ip`, `gateway`, `gateway_ip`,
`protocol`, `uptime`, `gpa_active`, `error`. The shape is frozen for scripts;
the `profile` key carries the active server name and keeps its old name for
compatibility. Waybar users add `--waybar` (or `--format waybar`) to get
`{"text": "● work", "alt": "connected", "class": "connected", "tooltip": "work · 10.22.32.92 · ESP · 01:23:45 · mode: portal → gateway"}`.
`text` is the state symbol plus the active server (or portal), `class` is one
of `connected`, `disconnected`, `connecting`, `error`, `no-backend`, `unknown`.
`--format`/`--waybar` require `--status`.

Environment: `GP_TUI_ASCII=1` (ASCII symbols/plain borders), `NO_COLOR=1`
(no colors).

---

## 13. Config file

`~/.config/gp-tui/config.toml`, written atomically. A broken file is backed up
as `config.toml.bak`; the app starts with defaults and reports
`Config warning; see logs`. Legacy single-server configs are migrated to a
server named `default`. The file still stores saved servers as `[[profiles]]`;
this internal key is kept for compatibility, while the UI calls them servers.
A brand-new install may have zero saved servers: the Servers page then shows
its empty state, and entering a portal from the startup prompt creates the
`default` server. Deleting the last server is refused
(`At least one server is required`), so once one exists it stays.

```toml
active = "work"

[[profiles]]
name = "work"
portal = "vpn.example.com"
username = "user@example.com"   # optional
backend = "auto"                # auto | official | gpclient
mode = "portal"                 # portal (default) | gateway — free backend
gateway = ""                    # empty = use the portal host
client_os = "linux"             # linux | windows | mac — free backend
```

Deleting, renaming, activating or editing a server saves immediately. Server
changes (activate/create/delete) are refused while connected or busy. When no
portal is configured (and gateway mode has no host), the app opens the Portal
editor on startup automatically.

---

## 14. Illustrative renderings

Illustrative renderings at fixed terminal sizes. Layout, spacing and copy
follow the implementation; colors are not represented and long lines may be
trimmed here.

### Home, 80×24, disconnected

```
╭ gp-tui v0.12.2  GlobalProtect ───────────────────────────────────────────────╮
│                                                                              │
│ Home   Servers   Logs    ? help                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭ Home ────────────────────────────────────────────────────────────────────────╮
│ ○ Disconnected                                                               │
│[c] Connect   2 servers   r refresh                                           │
│                                                                              │
│Server: vpn.iscte-iul.pt                                                      │
│Type: Portal Server                                                           │
│Gateway: Auto select                                                          │
│Profile: work                                                                 │
│official · pref auto · agent inactive (g)                                     │
│                                                                              │
│Connect to see IP, gateway and uptime.                                        │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
c connect · r refresh · ? all keys · 1/2/3 pages · q quit · a about · … ? more
```

### Home, 120×32, connected (wide layout)

```
╭ gp-tui v0.12.2  GlobalProtect ───────────────────────────────────────────────────────────────────────────────────────╮
│                                                                                                                      │
│ Home   Servers   Logs    ? help                                                                                      │
╰──────────────────────────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ Home ───────────────────────────────────────────────╮╭ Details ──────────────────────────────────────────────────────╮
│                                                     ││                                                               │
│ ● Connected                                         ││IP: 10.22.32.92                                                │
│ Active for 01:23:45                                 ││Gateway: vpn.iscte-iul.pt                                      │
│[d] Disconnect   2 servers   r refresh               ││Gateway IP: 10.22.32.91                                        │
│                                                     ││Protocol: IPSec                                                │
│Server: vpn.iscte-iul.pt                             ││Uptime: 01:23:45                                               │
│Type: Portal Server                                  ││                                                               │
│Gateway: Auto select                                 ││                                                               │
│Profile: work                                        ││                                                               │
│                                                     ││                                                               │
│official · pref auto · agent inactive (g)            ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
│                                                     ││                                                               │
╰─────────────────────────────────────────────────────╯╰───────────────────────────────────────────────────────────────╯
d disconnect · r refresh · ? all keys · 1/2/3 pages · q quit · a about · y diagnostics · g gpa · Space toggle
```

(The left/right split is 46%/54%; long lines wrap inside each panel.)

### Servers, 100×26

```
╭ gp-tui v0.12.2  GlobalProtect ───────────────────────────────────────────────────────────────────╮
│ ○ Disconnected                                                                                   │
│ Home   Servers   Logs    ? help                                                                  │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ Servers ─────────────────────────────────────────────────────────────────────────────────────────╮
│Active server: work                                                                               │
│                                                                                                  │
│  ● work                    vpn.iscte-iul.pt                                        auto  Portal  │
│›   home                    (no portal)                                         gpclient  Portal  │
│    lab long server name    vpn.example.com                                    official  Gateway  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
Enter activate · n/R/D servers · e settings · ? all keys · j/k move/scroll · 1/2/3 pages · … ? more
```

### Server settings, 100×28

```
╭ gp-tui v0.12.2  GlobalProtect ───────────────────────────────────────────────────────────────────╮
│ ○ Disconnected                                                                                   │
│ Home   Servers   Logs    ? help                                                                  │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ Server settings — work ──────────────────────────────────────────────────────────────────────────╮
│Connection                                                                                        │
│  Portal: vpn.iscte-iul.pt                                                                        │
│› Mode: gateway only                                                                              │
│  Gateway: vpn.iscte-iul.pt                                                                       │
│  Client OS: Windows                                                                              │
│                                                                                                  │
│Identity                                                                                          │
│  User (optional): user@example.com                                                               │
│                                                                                                  │
│Backend                                                                                           │
│  Backend: auto (active: gpclient (openconnect))                                                  │
│  SSL-only: n/a (official only)                                                                   │
│                                                                                                  │
│m: portal → gateway (default) or gateway only (one SAML).                                         │
│Saved in ~/.config/gp-tui/config.toml                                                             │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
│                                                                                                  │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
Enter edit/cycle · b backend · ? all keys · j/k move/scroll · 1/2/3 pages · q quit · … ? more
```

### Logs, 100×24, following

```
╭ gp-tui v0.12.2  GlobalProtect ───────────────────────────────────────────────────────────────────╮
│ ○ Disconnected                                                                                   │
│ Home   Servers   Logs    ? help                                                                  │
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
╭ Logs (following) ────────────────────────────────────────────────────────────────────────────────╮
│09:41:00 gp-tui v0.12.2 — unofficial GlobalProtect TUI                                            ↑
│09:41:00 backend: gpclient (openconnect)                                                          █
│09:41:00 preference: auto (press 'b' to cycle)                                                    █
│09:41:00 1 home · 2 servers · 3 logs · c connect · d disconnect · q quit                          █
│09:41:00 state: Waiting for browser                                                               █
│09:41:02 gpauth: opening browser for SSO                                                          █
│09:41:09 SSO complete                                                                             █
│09:41:09 state: Connecting                                                                        █
│09:41:10 > sudo -n gpclient connect vpn.example.com --cookie-on-stdin                             █
│09:41:11 gpclient: tunnel up on gpd0                                                              █
│09:41:11 state: Connected                                                                         █
│                                                                                                  █
│                                                                                                  █
│                                                                                                  █
│                                                                                                  █
│                                                                                                  █
│                                                                                                  ↓
╰──────────────────────────────────────────────────────────────────────────────────────────────────╯
/ search · L load · ? all keys · f follow · w wrap · Ctrl+d/u · j/k move/scroll · … ? more
```

### Logs search prompt

```
╭ Logs — search: state ───────────────────────────────────────────────────────────╮
│state: Waiting for browser                                                      ↑│
│state: Connecting                                                               █│
│state: Connected                                                                ▼│
╰─────────────────────────────────────────────────────────────────────────────────╯
Search: state█  3 matches
Enter apply · Esc cancel
```

### Help overlay (large terminal)

```
 ╭ Help ──────────────────────────────────────────────────────────────────────────────────────────╮
 │Pages                                                                                           │
 │Tab/l next page · Shift+Tab/h previous page · 1 Home · 2 Servers · 3 Logs · j/k move or scroll  │
 │Home                                                                                            │
 │c connect · d disconnect · r refresh · Space connect/disconnect · g start gpa (official)        │
 │Servers                                                                                         │
 │n new server · R rename server · e settings · D delete server · Enter activate                  │
 │Settings                                                                                        │
 │b backend · p portal · u user · g gateway · m toggle gateway-direct mode · o client OS · Enter  │
 │edit/cycle                                                                                      │
 │Logs                                                                                            │
 │/ search · L load · Up scroll up · Down scroll down · G/End end · Home start · PgUp page up ·   │
 │PgDn page down · f follow · w wrap · Ctrl+d/Ctrl+u half-page scroll                             │
 │Global                                                                                          │
 │? help · a about · q quit · Esc back or cancel · y diagnostics                                  │
 │Current: Disconnected · backend official globalprotect CLI · pref auto                          │
 │Backends: official CLI or free gpauth+gpclient                                                  │
 │MFA stays in the browser; VPN credentials are not stored.                                       │
 │Esc or ? to close                                                                               │
 ╰────────────────────────────────────────────────────────────────────────────────────────────────╯
```

### Sudo prompt over Home

```
╭ gp-tui v0.12.2  GlobalProtect ───────────────────────────────────────────────╮
│                                                                              │
│ Home   Servers   Logs    ? help                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
╭ Home ────────────────────────────────────────────────────────────────────────╮
│ ◐ Waiting for sudo                                                           │
│⠋ Working…   3 logs   ? help                                                  │
│Enter your sudo pa╭ sudo authentication ───────────────────╮                  │
│                  │Root is needed to create the VPN tunnel.│                  │
│Server: vpn.iscte-│                                        │                  │
│Type: Portal Serve│Password for manas: *******█            │                  │
│Gateway: Auto sele│                                        │                  │
│Profile: work     │                                        │                  │
│official · pref au│[Enter] Authenticate   [Esc] Cancel     │                  │
│                  │Kept in memory only; never saved.       │                  │
│Connect to see IP,╰────────────────────────────────────────╯                  │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
│                                                                              │
╰──────────────────────────────────────────────────────────────────────────────╯
Enter authenticate · Esc cancel
```
