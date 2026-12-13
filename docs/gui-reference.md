# GP Connect GUI reference

Reference for porting the **information architecture** of the official GP
Connect desktop app to `gp-tui`. It is not a visual clone and contains no code,
assets or artwork from the proprietary GUI.

- Target: GP Connect 3.7.1 desktop for Linux.
- Interfaces: Tauri webview and Native Shell. Both share the same pages and
  settings groups; the sidebar order below is the 3.7.1 settings tree and is
  cross-checked against the Native Shell labels.
- Purpose: define what each screen contains so `gp-tui` can use the same
  hierarchy, terminology and grouping while staying keyboard-first.

## 1. Surfaces

| Surface | Role |
|---|---|
| Main window | Connection home: state, server, gateway, connect/disconnect, details, banners |
| Settings window | Global preferences, split into eight sidebar categories |
| Connection Details sheet | Live tunnel details, DNS, routes and counters |
| Gateway picker | Manual gateway selection and gateway health |
| Sign-in / MFA / certificate sheets | Authentication follow-up |
| Trial and License sheets | Commercial licensing; not part of the free TUI |
| Update window | Release notes and update actions |
| About / third-party notices | Version, links, licences |
| Tray menu and notifications | Background status and quick actions |

The main window is the only entry point for connecting. Settings is a separate
window. Sub-flows are modal sheets over the main window; they do not replace it.

## 2. Main window (Home)

### 2.1 Frame

- Top bar: app identity, an overflow (`...`) menu, and a GitHub shortcut. The
  macOS build also shows the `GP Connect` title in the title bar.
- Body: a centred status block (shield, state label, active-time chip, small
  details card) followed by the server card.
- Bottom: a small About / License footer pill, plus optional banners above it.
- The window is deliberately sparse: one primary action, one server selector,
  one gateway selector. Everything advanced lives in Settings.

### 2.2 Connection states

| State | Main text | Notes |
|---|---|---|
| Service not running | `Service Not Running` | Background service unavailable; offers setup/retry |
| Initializing | `Initializing` | App/service handshake |
| Disconnected | `Not Connected` | Server card and Connect button |
| Preparing | `Preparing connection...` | Transition into sign-in |
| Portal sign-in | `Preparing portal sign-in...` | Portal flow |
| Gateway sign-in | `Preparing gateway sign-in...` | Direct-gateway flow |
| Authenticating | `Authenticating...` | Browser/credentials in progress |
| Portal config | `Retrieving Portal Config...` | Portal response being read |
| Gateway selection | `Waiting for Gateway Selection...` | User must pick a gateway |
| MFA | `Waiting for MFA...` | OTP/challenge sheet |
| Browser wait | `Waiting for browser…` | External-browser callback |
| Connecting | `Connecting` | Tunnel being established |
| Reconnecting | `Reconnecting` | Existing tunnel being restored |
| Connected | `Connected` | Active-time chip and details card |
| Disconnecting | `Disconnecting...` | Teardown |
| Error | `Error` / `Connection failed` | Error text and recovery actions |
| Internal network | `Internal network` | Direct internal network, no tunnel |
| Local proxy | `Local Proxy` | Proxy listeners active |

The status icon changes between disconnected, busy and connected. When
connected it shows a green shield and an `Active for HH:MM:SS` chip; the chip
opens Connection Details.

### 2.3 Disconnected layout

1. Large grey shield.
2. `Not Connected`.
3. Gateway chip: `Auto select` (or the selected gateway), with a chevron to
   open the gateway picker.
4. `Server address` label and a type selector: `Portal` or `Gateway`.
5. Saved-server field/dropdown; selecting another saved portal changes the
   target without opening Settings.
6. Primary `Connect` button.
7. `About` and `License` links.

### 2.4 Connected layout

1. Large green shield.
2. `Connected`.
3. `Active for HH:MM:SS` chip, with a chevron to open Connection Details.
4. Card with two rows:
   - `Gateway`: selected gateway (`Default` by default) with a dropdown.
   - `Server`: portal/server host, with a copy action.
5. Primary `Disconnect` button.
6. `About` and `License` links.

### 2.5 Error layout

- `Connection failed` plus the backend error message.
- Actions:
  - `Retry Again`
  - `Connection Details`
  - `Switch Gateway`
  - `Clear Credentials`
  - `Project Website`
  - copy error
- Certificate/TLS failures can open dedicated recovery sheets instead of the
  generic error state.

### 2.6 Server card behaviour

- The type selector switches between **Portal Server** (discover gateways
  automatically) and **Gateway Server** (connect directly to a gateway).
- The saved-server dropdown lists the portals already saved by the GUI. It also
  exposes new/manage actions; selecting an entry is enough to make it active.
- Changing server type or saved server while connected is refused with a clear
  message; disconnect first.
- `Connect` is disabled while a connection is in progress.
- The current server address can be copied.

### 2.7 Overflow menu

Observed entries:

- `What's New` (release highlights)
- `Connection Details` (disabled while disconnected)
- `Switch Gateway` (disabled when unavailable)
- `Clear Credentials`
- `Settings`
- `Project Website` (macOS panel)
- `Quit`

On the non-macOS panel the GitHub shortcut sits in the top bar and the overflow
menu carries the same actions without the project link.

### 2.8 Banners above the footer

The main window can show one or more banners:

- evaluation/trial status (`Free evaluation`, remaining time, offline grace);
- application update available;
- feature announcement / What's New;
- session-expiry warning with an `Extend Session` action;
- background-service or TLS warning.

Banners are informational and should not push the primary Connect/Disconnect
action off-screen.

## 3. Settings window

### 3.1 Shell

- Separate window titled **GP Connect Settings**.
- Left sidebar with icon + label; right side is a scrollable content pane.
- On narrow widths the sidebar collapses to a category dropdown.
- The active category is highlighted. Each page is a stack of sections; a
  section has a heading, a short description and one or more control rows.
- Changes are saved immediately. Destructive actions open a confirmation sheet.
- The sidebar order is:

| # | Category | Internal value |
|---|---|---|
| 1 | General | `general` |
| 2 | Connection | `connection` |
| 3 | Host Profile (HIP) | `hip` |
| 4 | Authentication | `authentication` |
| 5 | SSL/TLS | `tls` |
| 6 | License | `license` |
| 7 | Diagnostics | `diagnostics` |
| 8 | About | `about` |

General, Connection, Host Profile, Authentication and SSL/TLS are operational;
Diagnostics is support; License and About are app-level. This order is the
reference for the TUI Settings page.

### 3.2 General

Purpose: appearance, interface choice and desktop behaviour.

| Section | Controls |
|---|---|
| Appearance | Theme: `System`, `Light`, `Dark` |
| Interface | `Native Shell` / `Tauri` (Linux only; switching restarts the app) |
| Tray Icon | Icon appearance: `Automatic`, `Light panel`, `Dark panel` |
| Window | `Use Custom Rounded Corners` (where supported) |
| Menu Bar (macOS) | `Show in Menu Bar`, `Menu Bar Popover` |
| Launch & Resume | `Start in Background`, `Connect on Launch`, `Reconnect on Wake` |

Notes:

- `Start in Background` maps to starting minimized, without the main window.
- `Connect on Launch` connects to the default portal when the app starts.
- `Reconnect on Wake` resumes the portal connection after sleep/wake.
- Theme/interface/tray controls are GUI-specific. The TUI equivalent is
  terminal theme, `NO_COLOR`, `GP_TUI_ASCII` and a Waybar/tray integration.

### 3.3 Connection

Purpose: everything that changes how the tunnel is built.

| Section | Controls |
|---|---|
| Connection Mode / Traffic Routing | `System VPN` or `Local Proxy`; explanation of full-device routing vs per-app proxy; `Proxy Listeners` button when Local Proxy is selected |
| Client Identity | Reported OS: `Linux`, `Windows`, `Mac`; client-version details |
| Gateway Selection | `Auto` / `Manual`; explanatory text; default gateway details |
| Routing & DNS Helper | Built-in system helper vs custom administrator script; active script path; install/remove/inspect |
| Network Transport | Gateway IP preference: `Automatic`, `IPv4`, `IPv6`; `IPv4-Only Tunnel`; `Force TCP Transport` (disable DTLS); `Disable XML POST` |
| OpenConnect Options | `Local Hostname`, `Reconnect Timeout`, `MTU`, `Dead Peer Detection`; reset/apply |

Related sheets:

- **Proxy Listeners**: enable SOCKS5 and/or HTTP listeners, explicit ports
  (1024–65535) or automatic allocation; warning that listeners are local and
  unauthenticated; apply/cancel.
- **Routing Helper**: choose the built-in helper or an administrator-installed
  script; installing asks for privilege escalation.
- **OpenConnect Options**: advanced tunables with reset-to-defaults.
- **Client Version**: optional custom GlobalProtect version reported to the
  gateway; empty means the built-in default.

The TUI maps most of this to per-server settings (`mode`, `gateway`,
`client_os`, `client_version`, transport flags) and, later, global defaults.

### 3.4 Host Profile (HIP)

Purpose: device posture reporting.

| Section | Controls |
|---|---|
| Host Information Profile | `Submit Host Profile (HIP)` toggle; description of gateway requirements |
| Generation Mode | `Automatic Detection`, `Custom XML Template`, `Custom Script` |
| XML Template | Template path/size; `Edit XML…`; preview; last submitted report |
| Custom Script | Script path; execution privilege (`Run as current user` / `Run as administrator (approved snapshot)`); approval/verification state; details |
| Product Detection | Explanation and support contact for unlisted security software |
| Windows Updates | Refresh/check local Windows patch state (Windows only) |

Related sheets:

- **HIP XML editor**: edit the posture XML, save, preview.
- **HIP script configuration**: pick an executable, choose current-user vs
  approved-root execution, show approval status/hash, install/remove.
- **HIP preview / submitted report**: dry-run the generated report; show the
  last report acknowledged by the gateway.

The TUI starts with a simple HIP toggle and optional custom executable; the XML
editor and approval workflow arrive later.

### 3.5 Authentication

Purpose: sign-in method and client identity.

| Section | Controls |
|---|---|
| Sign-In | `Remember Session Cookies`; `Use System Browser`; browser selection (`Automatic`, Chrome, Edge, Firefox, Safari, `Other Browser…`) |
| Client Certificate | `Use Client Certificate Authentication`; certificate file (PKCS#12 or PEM); private key file; key passphrase; add/remove/configure |
| Certificate Identity | Displayed certificate identity; copy path; remove |

Related sheets:

- **Client certificate**: choose PKCS#12 (`.p12`/`.pfx`) or split PEM
  certificate + key; passphrase; validation errors; save/remove.
- **Browser picker**: automatic or explicit browser executable; “Other…” file
  picker.
- **Certificate recovery**: shown when the server requires a certificate or the
  configured one cannot be used; links to Authentication settings.

The TUI uses external-browser SSO, so `Use System Browser` is effectively
always on. Certificate fields are per-server and should be added before HIP.

### 3.6 SSL/TLS

Purpose: certificate validation policy.

| Section | Controls |
|---|---|
| Certificate Validation | `Ignore Certificate Errors` toggle; description that this allows self-signed or invalid TLS certificates |

This is a single-purpose page. In the TUI it can live under a per-server
“Advanced” section or a global security section; the official GUI treats it as
a global preference.

### 3.7 License

Purpose: commercial activation and trial management. Not applicable to the
free `gp-tui`; documented for completeness.

Contents include:

- current license/trial status, including offline grace and verification states;
- full license key entry, device label, activate/change/deactivate;
- active devices and activations;
- plans, pricing, orders, team/enterprise contact;
- trial start/verification (email + six-digit code), five-device limit,
  trial-expired messages;
- links to the customer portal.

The TUI should not offer license activation. Its About page only needs the MIT
licence of `gp-tui` and the “unofficial” disclaimer.

### 3.8 Diagnostics

Purpose: logs and recovery.

| Section | Controls |
|---|---|
| Logging | `Log Level` (`Automatic`, `Debug`, `Trace`); `View Logs…` |
| Maintenance & Recovery | `Reset All Settings…` (keeps portals, credentials and certificates); `Reset to Managed Configuration…` when a managed config exists |

Related sheets:

- **Logs viewer**: refresh, copy logs, close, log-file location, reveal folder;
  loading/error/empty states.
- **Reset settings** confirmation.
- **Managed reset** confirmation: removes local settings, portals, credentials
  and licence data, then restarts.

The TUI already has a Logs page and an in-app event log. Add log-level control
later; keep diagnostics export separate from the log view.

### 3.9 About

Purpose: version, updates, links and legal notices.

| Area | Contents |
|---|---|
| Identity | `GP Connect`, version/build, snapshot marker when applicable |
| Updates | up-to-date / available / checking / failed; `Check for Updates`, `Update Now`, `Last checked: …`, `View full changelog` |
| Update preference | `Check for Updates Automatically` |
| What's New | release highlights, feature highlights, link to release notes |
| Links | GitHub repository, Support, Terms, Privacy |
| Legal | © line, third-party software / licences sheet |

The TUI About page should contain:

- `gp-tui` version and build information;
- project URL and issue tracker;
- MIT licence;
- “unofficial, not affiliated with Palo Alto Networks” disclaimer;
- no GUI licensing or trial UI.

## 4. Dialogs and sheets

| Dialog | Opened from | Purpose / key controls |
|---|---|---|
| Server type | Home server card | Portal Server vs Gateway Server |
| Saved servers | Home server field | Select, add or manage saved portals |
| Switch Gateway | Home gateway chip / overflow menu | Gateway list, auto-select, health/issues, internal-host notice |
| Connection Details | Connected chip / overflow menu | Interface, IPs, gateway, MTU, DNS, split DNS, routes, counters; copy actions |
| Login credentials | Portal/gateway standard auth | Username, password, `Remember me`, sign in |
| Browser waiting | SSO flow | Instructions, `Browser didn't return?`, paste callback, finish |
| MFA / Security Challenge | Authentication flow | Challenge/OTP entry, submit/cancel |
| Client Certificate Required | Connection flow | Explanation and link to Authentication settings |
| Untrusted Certificate / TLS recovery | Connection flow | Cancel or ignore and reconnect |
| Client Certificate editor | Authentication | PKCS#12 or PEM + key + passphrase |
| Proxy Listeners | Connection / Traffic Routing | SOCKS5 and HTTP listeners, ports 1024–65535 or automatic |
| OpenConnect Options | Connection | Local hostname, reconnect timeout, MTU, DPD; reset/apply |
| Routing Helper | Connection | Built-in helper or custom administrator script; install/remove |
| Client Version | Connection / Client Identity | Optional gateway-reported version |
| HIP XML editor | Host Profile (HIP) | Edit, save and preview posture XML |
| HIP script configuration | Host Profile (HIP) | Script path, execution privilege, approval state |
| HIP report preview | Host Profile (HIP) | Dry-run generated report; last submitted report |
| Trial / License | License / banners | Activation, verification, device management |
| Reset settings | Diagnostics | Confirmation for defaults or managed reset |
| Update window | About / banners | What's New, release notes, update action |
| About / third-party notices | About / footer | Version, links, licences |
| Logs viewer | Diagnostics | Refresh, copy, close, file location |
| Announcement drawer | What's New banner | Feature details |
| Background service setup | Startup | Service not running/missing/approval states |

## 5. Tray menu and notifications

The tray/menu-bar surface is a compact version of Home:

- current status (`Connected`, `Disconnected`, `Connecting`, `Error`, etc.);
- Connect/Disconnect toggle;
- Open GP Connect;
- Switch Gateway when relevant;
- Settings;
- Check for Updates;
- Quit.

Notifications cover unexpected disconnects, session expiry/extension, update
availability, licence/trial state and background-service problems.

TUI equivalent:

- Waybar module via `gp-tui --status --waybar` (already implemented);
- optional desktop notifications via `notify-send` for connect/disconnect/error;
- no tray icon inside the TUI.

## 6. Mapping to `gp-tui`

| GP Connect surface | `gp-tui` destination | Phase |
|---|---|---|
| Main window / Home | **Home** page (redesigned Status) | 0 |
| Saved servers dropdown | **Servers** page + Home selector | 0 |
| Server type | Home selector and server settings | 0 |
| Gateway picker | Home modal / Servers detail | 0 |
| Connection Details | Home “Details” panel or modal | 0 |
| Settings > General | Global Settings: launch/behaviour; appearance only where meaningful | 2 |
| Settings > Connection | Per-server settings (transport, gateway, client OS) + global defaults | 1–2 |
| Settings > Authentication | Per-server certificate fields and sign-in options | 1 |
| Settings > Host Profile (HIP) | Per-server HIP fields | 1 |
| Settings > SSL/TLS | Per-server/global advanced option | 2 |
| Settings > License | Omit; About shows MIT licence | — |
| Settings > Diagnostics | **Logs** page + diagnostics export | 0 |
| Settings > About | **About** modal/page | 0 |
| Tray menu | Waybar + notifications | 2 |
| Update window | Package manager / project releases; no in-app updater | — |
| Native Shell / Tauri choice | Not applicable | — |

### Global vs per-server

Mirror the GUI split:

- **Global settings**: theme/appearance, launch behaviour, notifications,
  update policy, log level, default transport preferences.
- **Per-server settings**: portal, username, server type, gateway, client OS,
  certificates, HIP source, certificate/TLS exceptions, OpenConnect options.

The current `gp-tui` stores most of these per profile. Keep that model and add a
small global settings layer only when there are real global options.

### Proposed TUI pages

1. **Home** — status, active server, type, gateway, Connect/Disconnect,
   duration, details, quick links to Servers/Settings/Logs/About.
2. **Servers** — saved portals; per-server settings grouped as Connection,
   Authentication, HIP, Advanced.
3. **Logs** — the existing log page, renamed/positioned as Diagnostics.
4. **Settings** — global only; categories appear as features land. Do not create
   empty category screens just to match the GUI.
5. **About** — version, links, MIT licence, disclaimer.
6. **Modals** — server type, gateway picker, connection details, certificate,
   HIP, proxy listeners, OpenConnect, reset confirmations, help.

The GUI’s eight categories are a good checklist, not a requirement to ship all
eight on day one.

## 7. Deliberately not ported

- Commercial licence activation, trials, orders and device management.
- In-app auto-update; Arch packaging handles upgrades.
- Native Shell vs Tauri interface choice.
- macOS-specific menu-bar controls, rounded corners and “Move to Applications”.
- Embedded webview sign-in; `gp-tui` keeps the system browser.
- Managed enterprise configuration.
- Mouse-specific layout. The TUI uses the same hierarchy but keyboard-first,
  denser layouts and inline editors.

## 8. Interaction rules for the TUI

- One primary action per screen; `Connect`/`Disconnect` is always visible on
  Home.
- Keep the GUI’s labels for shared concepts: `Server address`, `Portal Server`,
  `Gateway Server`, `Auto select`, `Connection Details`, `Switch Gateway`,
  `Sign-In`, `Host Profile (HIP)`, `SSL/TLS`, `Diagnostics`, `About`.
- Show connection state at the top of Home and in the Waybar output.
- Block server/profile changes while connected or busy, with the same
  “disconnect first” wording.
- Global settings and per-server settings must not be mixed in one flat list.
- Use modals for destructive or multi-step actions; use inline editors for
  single fields.
- Do not show a category/feature that does not exist yet. Add sections when the
  backing feature is implemented.
- Keep the ASCII/`NO_COLOR` fallbacks for every new screen.

## 9. Phase plan

### Phase 0 — align the shell

- Redesign Home: shield/state, active server, type, Connect/Disconnect,
  duration, details, About link.
- Rename Profiles to Servers in the UI; group per-server settings.
- Add About (version, MIT, disclaimer, project links).
- Keep Logs; update docs and render tests.

### Phase 1 — parity for connection identity

- Per-server certificates (PKCS#12/PEM, key, passphrase).
- Per-server HIP (toggle, custom XML/script later).
- Client version and reported OS.
- Surface these as sections in Servers, not as new top-level pages.

### Phase 2 — global settings and desktop behaviour

- Global Settings categories, starting with:
  - General: auto-connect, notifications, log level.
  - Connection: default transport, reconnect, MTU, DPD.
  - Diagnostics: log level, export, open log folder.
- Waybar/tray behaviour and `notify-send`.
- Cookie cache / remember session.

### Phase 3 — advanced routing

- Proxy listeners (SOCKS5/HTTP), routing helper selection, split routing.
- This is the main area where `gpclient` does not provide the GUI’s behaviour;
  it needs a separate backend/proxy implementation.

### Phase 4 — polish

- Session-expiry handling and reconnect UX.
- Profile import/export.
- Better narrow-terminal layouts and accessibility of keyboard flow.

## 10. Open questions

- Which official interface should be the reference for exact spacing:
  Tauri webview or Native Shell? The information architecture is the same; only
  rendering differs.
- Should “Servers” be a separate page or only a Home dropdown plus a management
  modal? A separate page is recommended for keyboard use.
- Should global settings live in a fourth top-level tab or be opened with `s`?
  A fourth tab is clearer, but only once there is more than one real global
  category.
- Which certificate password storage policy: session prompt only, or system
  keyring? Never plain text in `config.toml`.
