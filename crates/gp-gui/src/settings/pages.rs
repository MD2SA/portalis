use super::*;
use crate::desktop::passwordless;

impl SettingsView {
    pub(super) fn refresh_passwordless(&mut self, cx: &mut Context<Self>) {
        if self.passwordless_checking || self.passwordless_waiting {
            return;
        }
        self.passwordless_checking = true;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let status = cx
                .background_executor()
                .spawn(async { passwordless::status() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.passwordless_checking = false;
                this.passwordless_status = Some(status);
                cx.notify();
            });
        })
        .detach();
    }

    fn passwordless_action(&mut self, cx: &mut Context<Self>) {
        if self.passwordless_checking || self.passwordless_waiting {
            return;
        }
        self.passwordless_waiting = true;
        self.feedback = None;
        cx.notify();
        cx.spawn(async move |this, cx| {
            let result = cx
                .background_executor()
                .spawn(async { passwordless::disable() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.passwordless_waiting = false;
                this.passwordless_checking = true;
                this.feedback = Some(passwordless_feedback(result));
                cx.notify();
            });
            let status = cx
                .background_executor()
                .spawn(async { passwordless::status() })
                .await;
            let _ = this.update(cx, |this, cx| {
                this.passwordless_checking = false;
                this.passwordless_status = Some(status);
                cx.notify();
            });
        })
        .detach();
    }

    fn passwordless_button(
        &self,
        id: &'static str,
        label: &'static str,
        cx: &mut Context<Self>,
    ) -> Stateful<Div> {
        div()
            .id(id)
            .h(px(26.0))
            .px(px(10.0))
            .flex()
            .items_center()
            .rounded(px(6.0))
            .border_1()
            .border_color(theme::border())
            .bg(theme::surface())
            .text_size(px(10.5))
            .font_weight(gpui::FontWeight::MEDIUM)
            .text_color(theme::text())
            .cursor_pointer()
            .hover(|this| this.bg(theme::surface_raised()))
            .child(label)
            .on_click(cx.listener(move |this, _, window, cx| {
                window.blur(cx);
                this.passwordless_action(cx);
            }))
    }

    fn passwordless_control(&self, cx: &mut Context<Self>) -> Div {
        if self.passwordless_waiting {
            return div()
                .text_size(px(10.5))
                .text_color(theme::muted())
                .child("Waiting for authorization…");
        }
        if self.passwordless_checking || self.passwordless_status.is_none() {
            return div()
                .text_size(px(10.5))
                .text_color(theme::muted())
                .child("Checking…");
        }
        let Some(status) = self.passwordless_status.as_ref() else {
            return div();
        };
        div()
            .flex()
            .flex_col()
            .items_end()
            .gap(px(6.0))
            .when(status.helper, |this| {
                this.child(
                    div()
                        .text_size(px(10.5))
                        .font_weight(gpui::FontWeight::MEDIUM)
                        .text_color(theme::success())
                        .child("Enabled — Portalis helper (polkit)"),
                )
            })
            .when(!status.helper, |this| {
                this.child(ui::read_only_value(
                    "Install the Portalis package to connect without a password",
                    360.0,
                ))
            })
            .when(status.legacy_rule, |this| {
                this.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.0))
                        .child(
                            div()
                                .max_w(px(210.0))
                                .text_size(px(10.0))
                                .line_height(px(13.0))
                                .text_color(theme::warning())
                                .child(
                                    "An old sudo rule from a previous version is still installed",
                                ),
                        )
                        .child(self.passwordless_button(
                            "passwordless-remove-old",
                            "Remove old sudo rule",
                            cx,
                        )),
                )
            })
    }

    pub(super) fn general_page(&self, cx: &mut Context<Self>) -> Div {
        let config_path = portalis_vpn::config::Config::path()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "Config directory unavailable".to_string());

        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Privileges",
                        "How Portalis starts gpclient with root privileges.",
                    ))
                    .child(ui::card(vec![ui::setting_row(
                        "Connect without a password",
                        "Packaged installs connect without a password through the Portalis helper.",
                        self.passwordless_control(cx),
                        true,
                    )
                    .into_any_element()])),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Diagnostics",
                        "Logs and configuration file location.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Logs",
                            "Browse engine and backend output, search, copy or export with secrets redacted.",
                            div()
                                .id("diagnostics-open-logs")
                                .h(px(28.0))
                                .px(px(12.0))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(7.0))
                                .border_1()
                                .border_color(theme::border())
                                .bg(theme::surface())
                                .text_size(px(10.5))
                                .font_weight(gpui::FontWeight::MEDIUM)
                                .text_color(theme::text())
                                .cursor_pointer()
                                .hover(|this| this.bg(theme::surface_raised()))
                                .child("Open logs")
                                .on_click(cx.listener(|_, _, _, cx| {
                                    crate::desktop::open_logs(cx);
                                })),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Config file",
                            "Configuration file read and written by portalis.",
                            ui::read_only_value(config_path, 360.0),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
    }

    pub(super) fn connection_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let (profile, notice) = {
            let store = self.store.read(cx);
            (
                store.profile_display().to_string(),
                store.notice().map(str::to_string),
            )
        };
        let mode = self.form.mode;
        let client_os = self.form.client_os;
        let backend = self.form.backend;

        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .when_some(notice, |this, notice| {
                this.child(self.notice_banner(notice))
            })
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(
                        "Current connection",
                        "Edits save to the portalis config file.",
                    ))
                    .child(ui::card(vec![
                        ui::setting_row(
                            "Profile",
                            "The active saved profile, or No profile for an ad-hoc connection.",
                            ui::read_only_value(profile, 360.0),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Portal",
                            "Portal host used in Portal mode.",
                            self.field_control(Field::Portal, 360.0, window, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "User",
                            "Optional username passed to the selected backend.",
                            self.text_input(Field::Username, 300.0, window, cx),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Mode",
                            "Portal discovers gateways; Gateway connects directly.",
                            self.selector(
                                "connection-mode",
                                &[
                                    (ConnectMode::Portal, "Portal"),
                                    (ConnectMode::Gateway, "Gateway"),
                                ],
                                mode,
                                |this, mode| this.form.mode = mode,
                                cx,
                            ),
                            false,
                        )
                        .into_any_element(),
                        if mode == ConnectMode::Portal {
                            ui::setting_row(
                                "Gateway",
                                "Gateway used after portal sign-in. Gateways appear here once a connection has reported them; Auto tries them in priority order. Saving a different gateway while connected reconnects to it.",
                                self.gateway_picker(cx),
                                false,
                            )
                            .into_any_element()
                        } else {
                            ui::setting_row(
                                "Gateway",
                                "Direct-mode gateway. Empty means the portal host is used.",
                                self.field_control(Field::Gateway, 360.0, window, cx),
                                false,
                            )
                            .into_any_element()
                        },
                        ui::setting_row(
                            "Client OS",
                            "Operating system reported to the gateway.",
                            self.selector(
                                "connection-client-os",
                                &[
                                    (ClientOs::Linux, "Linux"),
                                    (ClientOs::Windows, "Windows"),
                                    (ClientOs::Mac, "Mac"),
                                ],
                                client_os,
                                |this, client_os| this.form.client_os = client_os,
                                cx,
                            ),
                            false,
                        )
                        .into_any_element(),
                        ui::setting_row(
                            "Backend",
                            "Backend preference used by portalis. Auto prefers the official CLI.",
                            self.selector(
                                "connection-backend",
                                &[
                                    (BackendPreference::Auto, "auto"),
                                    (BackendPreference::Official, "official"),
                                    (BackendPreference::Gpclient, "gpclient"),
                                ],
                                backend,
                                |this, backend| this.form.backend = backend,
                                cx,
                            ),
                            true,
                        )
                        .into_any_element(),
                    ])),
            )
            .child(self.openconnect_card(window, cx))
            .when_some(self.backend_scope_note(), |this, note| this.child(note))
            .child(
                div()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::accent_line())
                    .bg(theme::accent_soft())
                    .p(px(14.0))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(ui::icon("icons/info.svg", 16.0, theme::accent()))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(3.0))
                            .child(
                                div()
                                    .text_size(px(11.5))
                                    .font_weight(gpui::FontWeight::MEDIUM)
                                    .text_color(theme::text())
                                    .child("Saved to the portalis config file"),
                            )
                            .child(
                                div()
                                    .text_size(px(11.0))
                                    .line_height(px(16.0))
                                    .text_color(theme::muted())
                                    .child(
                                        "Save changes updates this page and the HIP, Authentication and SSL/TLS pages on the current connection. Passwords, key passphrases and session data are never stored here. Home reloads the new values immediately, and an active tunnel keeps running.",
                                    ),
                            ),
                    ),
            )
    }

    fn editable_page(
        &self,
        heading: (&'static str, &'static str),
        rows: Vec<gpui::AnyElement>,
    ) -> Div {
        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .when_some(self.backend_scope_note(), |this, note| this.child(note))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(heading.0, heading.1))
                    .child(ui::card(rows)),
            )
    }

    pub(super) fn hip_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        self.editable_page(
            (
                "Host Information Profile",
                "Saved on the current profile and passed to gpclient connect.",
            ),
            vec![
                ui::setting_row(
                    "Send HIP report",
                    "Submit a HIP report when the gateway asks for device posture (--hip).",
                    self.toggle(
                        "hip-enabled",
                        self.form.hip,
                        |this, value| this.form.hip = value,
                        cx,
                    ),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "HIP script",
                    "Optional custom executable (absolute path). It runs as your user, not root.",
                    self.field_control(Field::HipScript, 320.0, window, cx),
                    true,
                )
                .into_any_element(),
            ],
        )
    }

    pub(super) fn authentication_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let auth_method = self.form.auth_method;
        let mut rows = vec![ui::setting_row(
            "Sign-in method",
            "How you sign in to the portal: browser single sign-on, or a username and password typed in portalis.",
            self.selector(
                "auth-method",
                &[
                    (AuthMethod::Sso, AuthMethod::Sso.label()),
                    (AuthMethod::Password, AuthMethod::Password.label()),
                ],
                auth_method,
                |this, method| this.form.auth_method = method,
                cx,
            ),
            false,
        )
        .into_any_element()];
        if auth_method == AuthMethod::Sso {
            rows.push(
                ui::setting_row(
                    "Browser",
                    "Browser that opens for single sign-on (--browser).",
                    self.selector(
                        "auth-browser",
                        &[
                            (AuthBrowser::Auto, AuthBrowser::Auto.label()),
                            (AuthBrowser::Default, AuthBrowser::Default.label()),
                            (AuthBrowser::Chrome, AuthBrowser::Chrome.label()),
                            (AuthBrowser::Firefox, AuthBrowser::Firefox.label()),
                        ],
                        self.form.browser,
                        |this, browser| this.form.browser = browser,
                        cx,
                    ),
                    false,
                )
                .into_any_element(),
            );
        }
        rows.extend([
            ui::setting_row(
                "Client certificate",
                "PKCS#12 (.p12/.pfx) bundle or PEM certificate (--certificate).",
                self.field_control(Field::Certificate, 320.0, window, cx),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Private key",
                "Separate PEM key for a PEM certificate (--sslkey). Leave empty for PKCS#12.",
                self.field_control(Field::SslKey, 320.0, window, cx),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Client version",
                "GlobalProtect version reported to the server (--client-version).",
                self.field_control(Field::ClientVersion, 220.0, window, cx),
                true,
            )
            .into_any_element(),
            ui::setting_row(
                "Fix OpenSSL renegotiation",
                "Work around 'unsafe legacy renegotiation' errors on older servers (--fix-openssl).",
                self.toggle(
                    "auth-fix-openssl",
                    self.form.fix_openssl,
                    |this, value| this.form.fix_openssl = value,
                    cx,
                ),
                false,
            )
            .into_any_element(),
        ]);
        self.editable_page(
            (
                "Client identity",
                "Passed to both gpauth and gpclient for the current profile.",
            ),
            rows,
        )
        .when(
            auth_method == AuthMethod::Password && self.form.username_is_empty(),
            |this| {
                this.child(self.note(
                    theme::warning(),
                    "Username required",
                    "Username and password sign-in needs a username; set it on the Connection page."
                        .to_string(),
                ))
            },
        )
        .child(self.note(
            theme::accent(),
            "Encrypted keys are not supported",
            "gpclient only accepts a key passphrase on its command line, where other local users can read it. portalis never stores or passes one: use an unencrypted key or a PKCS#12 bundle without a password, readable only by you (chmod 600).".to_string(),
        ))
    }

    pub(super) fn tls_page(&self, cx: &mut Context<Self>) -> Div {
        let ignoring = self.form.ignore_tls_errors;
        self.editable_page(
            (
                "Certificate validation",
                "Server certificates are verified against the system trust store.",
            ),
            vec![ui::setting_row(
                "Ignore TLS errors",
                "Accept invalid or untrusted server certificates (--ignore-tls-errors). Unsafe.",
                self.toggle(
                    "tls-ignore-errors",
                    ignoring,
                    |this, value| this.form.ignore_tls_errors = value,
                    cx,
                ),
                true,
            )
            .into_any_element()],
        )
        .when(ignoring, |this| {
            this.child(self.note(
                theme::error(),
                "Certificate checks are disabled for this profile",
                "Anyone between you and the server can impersonate the portal or gateway and capture your sign-in. Only use this to diagnose a known server, and turn it off afterwards. gpclient also needs this flag before its connect subcommand.".to_string(),
            ))
        })
        .child(self.note(
            theme::muted(),
            "Custom CA bundle",
            "gpclient and gpauth have no option for a custom CA bundle. Add your organization's CA to the system trust store instead (for example with trust anchor or update-ca-certificates).".to_string(),
        ))
    }

    fn gateway_picker(&self, cx: &mut Context<Self>) -> Div {
        let known = self.store.read(cx).known_gateways();
        let selected = self.form.selected_gateway.clone();
        let mut options: Vec<(String, String)> = vec![(String::new(), "Auto select".to_string())];
        options.extend(
            known
                .iter()
                .map(|gateway| (gateway.address.clone(), gateway.label())),
        );
        if !selected.is_empty()
            && !known
                .iter()
                .any(|gateway| gateway.address.eq_ignore_ascii_case(&selected))
        {
            options.push((
                selected.clone(),
                KnownGateway {
                    name: String::new(),
                    address: selected.clone(),
                }
                .label(),
            ));
        }

        div()
            .max_w(px(360.0))
            .flex()
            .flex_wrap()
            .justify_end()
            .gap(px(4.0))
            .children(
                options
                    .into_iter()
                    .enumerate()
                    .map(|(index, (value, label))| {
                        let active = value.eq_ignore_ascii_case(&selected);
                        div()
                            .id(gpui::ElementId::named_usize(
                                "connection-gateway-choice",
                                index,
                            ))
                            .h(px(26.0))
                            .px(px(10.0))
                            .flex()
                            .items_center()
                            .rounded(px(6.0))
                            .border_1()
                            .cursor_pointer()
                            .text_size(px(10.5))
                            .font_weight(gpui::FontWeight::MEDIUM)
                            .when(active, |this| {
                                this.border_color(theme::accent_line())
                                    .bg(theme::accent_soft())
                                    .text_color(theme::accent())
                            })
                            .when(!active, |this| {
                                this.border_color(theme::border())
                                    .bg(theme::bg())
                                    .text_color(theme::muted())
                                    .hover(|this| {
                                        this.bg(theme::surface_raised()).text_color(theme::text())
                                    })
                            })
                            .child(label)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                window.blur(cx);
                                this.form.selected_gateway = value.clone();
                                this.feedback = None;
                                cx.notify();
                            }))
                            .into_any_element()
                    }),
            )
    }

    fn openconnect_card(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let csc = self.form.csc;
        div()
            .flex()
            .flex_col()
            .child(ui::section_heading(
                "Tunnel options",
                "OpenConnect settings passed to gpclient connect for this profile. Empty uses the default.",
            ))
            .child(ui::card(vec![
                ui::setting_row(
                    "MTU",
                    "Request this MTU from the server (--mtu, 576–9000).",
                    self.field_control(Field::Mtu, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "DPD interval",
                    "Force dead peer detection every N seconds (--force-dpd).",
                    self.field_control(Field::DpdInterval, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Reconnect timeout",
                    "Give up reconnecting after N seconds (--reconnect-timeout).",
                    self.field_control(Field::ReconnectTimeout, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Disable DTLS",
                    "Use TLS only; no DTLS or ESP (--no-dtls).",
                    self.toggle("openconnect-no-dtls", self.form.no_dtls, |this, value| this.form.no_dtls = value, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Disable IPv6",
                    "Do not request IPv6 connectivity (--disable-ipv6).",
                    self.toggle(
                        "openconnect-disable-ipv6",
                        self.form.disable_ipv6,
                        |this, value| this.form.disable_ipv6 = value,
                        cx,
                    ),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Legacy login (no XML POST)",
                    "Use the older login form some portals require (--no-xmlpost).",
                    self.toggle(
                        "openconnect-no-xmlpost",
                        self.form.no_xmlpost,
                        |this, value| this.form.no_xmlpost = value,
                        cx,
                    ),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Local hostname",
                    "Hostname reported to the server (--local-hostname). Empty uses this machine's name.",
                    self.field_control(Field::LocalHostname, 220.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Tunnel interface",
                    "Name of the tunnel network interface (--interface). Empty lets gpclient choose.",
                    self.field_control(Field::Interface, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "VPNC script",
                    "Script that sets routes and DNS (--script). Empty uses gpclient's default; must be executable.",
                    self.field_control(Field::VpncScript, 320.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Client-side checks (CSC)",
                    "Run the server's client-side checks (--csc).",
                    self.selector(
                        "openconnect-csc",
                        &[
                            (CscMode::Auto, CscMode::Auto.label()),
                            (CscMode::Yes, CscMode::Yes.label()),
                            (CscMode::No, CscMode::No.label()),
                        ],
                        csc,
                        |this, csc| this.form.csc = csc,
                        cx,
                    ),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Debug logging",
                    "More detailed gpclient output in Logs (-v).",
                    self.toggle(
                        "openconnect-verbose",
                        self.form.verbose,
                        |this, value| this.form.verbose = value,
                        cx,
                    ),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Extra arguments",
                    "Advanced: other gpclient connect options not covered above, separated by spaces. Each must start with '-'; write values as --option=value. Passed directly, never through a shell.",
                    self.field_control(Field::ExtraArgs, 320.0, window, cx),
                    true,
                )
                .into_any_element(),
            ]))
    }
}
