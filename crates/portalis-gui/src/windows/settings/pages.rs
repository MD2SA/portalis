use super::*;
use crate::desktop::passwordless;

impl SettingsView {
    fn backend_status(&self, cx: &App) -> Option<(bool, &'static str)> {
        cx.try_global::<crate::HomeHandle>().map(|handle| {
            let home = handle.0.read(cx);
            (home.backend_installed(), home.backend_label())
        })
    }

    fn copy_backend_command(&mut self, cx: &mut Context<Self>) {
        let Some(command) = crate::components::backend_help::install_guide().command else {
            return;
        };
        cx.write_to_clipboard(gpui::ClipboardItem::new_string(command.to_string()));
        self.backend_command_copied = true;
        cx.notify();
    }

    fn check_backend_again(&mut self, cx: &mut Context<Self>) {
        let home = cx
            .try_global::<crate::HomeHandle>()
            .map(|handle| handle.0.clone());
        if let Some(home) = home {
            home.update(cx, |home, cx| home.check_backend_again(cx));
        }
        self.feedback = None;
        cx.notify();
    }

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
            .a11y_button(label, true)
            .hover(|this| this.bg(theme::surface_raised()))
            .child(label)
            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                if matches!(event, ClickEvent::Mouse(_) | ClickEvent::Touch(_)) {
                    window.blur(cx);
                }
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
                        .child("Enabled through the Portalis helper"),
                )
            })
            .when(!status.helper, |this| {
                this.child(ui::read_only_value(
                    "Install the Portalis package to enable this",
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
        div()
            .flex()
            .flex_col()
            .gap(px(ui::PAGE_GAP))
            .child(crate::windows::settings::desktop_card::card(cx))
            .child(self.session_card(cx))
    }

    pub(super) fn privileges_page(&self, cx: &mut Context<Self>) -> Div {
        let config_path = portalis_core::config::Config::path()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "Config directory unavailable".to_string());
        let (backend_installed, backend_label) = self.backend_status(cx).unwrap_or((true, "none"));
        let missing_card = (!backend_installed).then(|| {
            crate::components::backend_help::missing_card(
                "settings-backend",
                crate::components::backend_help::install_guide(),
                self.backend_command_copied,
                cx,
                |this, _, cx| this.copy_backend_command(cx),
                |this, _, cx| this.check_backend_again(cx),
            )
        });
        let backend_control = if backend_installed {
            div()
                .flex()
                .items_center()
                .gap(px(6.0))
                .child(ui::dot(5.0, theme::success()))
                .child(ui::read_only_value(backend_label.to_string(), 240.0))
        } else {
            div()
                .text_size(px(11.5))
                .font_weight(gpui::FontWeight::MEDIUM)
                .text_color(theme::warning())
                .child("Not installed")
        };

        div()
            .flex()
            .flex_col()
            .gap(px(ui::PAGE_GAP))
            .when_some(missing_card, |this, card| this.child(card))
            .child(ui::section(
                "Privileges",
                "How Portalis gets administrator access.",
                vec![ui::setting_row(
                    "Connect without a password",
                    "Uses the Portalis helper instead of asking for a password.",
                    self.passwordless_control(cx),
                    true,
                )
                .into_any_element()],
            ))
            .child(ui::section(
                "Diagnostics",
                "Backend, logs and configuration file location.",
                vec![
                    ui::setting_row(
                        "VPN backend",
                        "GlobalProtect client required for connections.",
                        backend_control,
                        false,
                    )
                    .into_any_element(),
                    ui::setting_row(
                        "Logs",
                        "Engine and backend output. Search, copy or export with secrets hidden.",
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
                            .a11y_button("Open logs", true)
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
                        "Where portalis keeps its settings.",
                        ui::read_only_value(config_path, 360.0),
                        true,
                    )
                    .into_any_element(),
                ],
            ))
    }

    pub(super) fn connection_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let notice = self.store.read(cx).notice().map(str::to_string);
        let mode = self.form.mode;
        let client_os = self.form.client_os;
        let backend = self.form.backend;

        div()
            .flex()
            .flex_col()
            .gap(px(ui::PAGE_GAP))
            .when_some(notice, |this, notice| {
                this.child(self.notice_banner(notice))
            })
            .child(ui::section(
                "Server",
                "Where to connect and how to reach the gateway.",
                vec![
                    ui::setting_row(
                        "Portal",
                        "Portal address for Portal mode.",
                        self.field_control(Field::Portal, 360.0, window, cx),
                        false,
                    )
                    .into_any_element(),
                    ui::setting_row(
                        "User",
                        "Optional username for sign-in.",
                        self.text_input(Field::Username, 300.0, window, cx),
                        false,
                    )
                    .into_any_element(),
                    ui::setting_row(
                        "Mode",
                        "Portal finds gateways for you. Gateway connects directly.",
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
                            "Gateway to use after portal sign-in. The list fills after the first connection. Auto picks by priority. Changing it while connected reconnects.",
                            self.gateway_picker(cx),
                            false,
                        )
                        .into_any_element()
                    } else {
                        ui::setting_row(
                            "Gateway",
                            "Gateway for Gateway mode. Empty uses the portal address.",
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
                        "Tool used to connect. Auto prefers the official CLI.",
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
                ],
            ))
            .child(self.openconnect_card(window, cx))
            .when_some(self.backend_scope_note(), |this, note| this.child(note))
    }

    fn editable_page(
        &self,
        heading: (&'static str, &'static str),
        rows: Vec<gpui::AnyElement>,
        extra_help: Option<HelpContent>,
        cx: &mut Context<Self>,
    ) -> Div {
        let entries: Vec<HelpContent> = [extra_help, self.backend_scope_help()]
            .into_iter()
            .flatten()
            .collect();
        let heading = if entries.is_empty() {
            ui::section_heading(heading.0, heading.1)
        } else {
            ui::section_heading_with_help(heading.0, heading.1, self.help_control(entries, cx))
        };
        div()
            .flex()
            .flex_col()
            .gap(px(ui::PAGE_GAP))
            .when_some(self.backend_scope_note(), |this, note| this.child(note))
            .child(ui::section_with_heading(heading, rows))
    }

    pub(super) fn hip_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        self.editable_page(
            ("Host Information Profile", "Saved with this server."),
            vec![
                ui::setting_row(
                    "Send HIP report",
                    "Send a device posture report when the gateway asks.",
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
                    "Optional script (absolute path). Runs as your user, not root.",
                    self.field_control(Field::HipScript, 320.0, window, cx),
                    true,
                )
                .into_any_element(),
            ],
            None,
            cx,
        )
    }

    pub(super) fn authentication_page(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let auth_method = self.form.auth_method;
        let mut rows = vec![ui::setting_row(
            "Sign-in method",
            "Sign in with your browser, or with a username and password.",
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
                    "Browser used for single sign-on.",
                    self.selector(
                        "auth-browser",
                        &[
                            (AuthBrowser::Auto, AuthBrowser::Auto.label()),
                            (AuthBrowser::Default, AuthBrowser::Default.label()),
                            (AuthBrowser::Chrome, AuthBrowser::Chrome.label()),
                            (AuthBrowser::Firefox, AuthBrowser::Firefox.label()),
                            (AuthBrowser::Embedded, AuthBrowser::Embedded.label()),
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
                "PKCS#12 (.p12/.pfx) bundle or PEM certificate.",
                self.field_control(Field::Certificate, 320.0, window, cx),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Private key",
                "Key for a PEM certificate. Leave empty for PKCS#12.",
                self.field_control(Field::SslKey, 320.0, window, cx),
                false,
            )
            .into_any_element(),
            ui::setting_row(
                "Client version",
                "GlobalProtect version reported to the server.",
                self.field_control(Field::ClientVersion, 220.0, window, cx),
                true,
            )
            .into_any_element(),
            ui::setting_row(
                "Fix OpenSSL renegotiation",
                "Work around 'unsafe legacy renegotiation' errors on older servers.",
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
                "Certificate and identity used by this server.",
            ),
            rows,
            Some(HELP_ENCRYPTED_KEYS),
            cx,
        )
        .when(
            auth_method == AuthMethod::Password && self.form.username_is_empty(),
            |this| {
                this.child(self.note(
                    theme::warning(),
                    "Username required",
                    "Password sign-in needs a username. Set it in the Connection tab.".to_string(),
                ))
            },
        )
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
                "Accept invalid or untrusted server certificates. Unsafe.",
                self.toggle(
                    "tls-ignore-errors",
                    ignoring,
                    |this, value| this.form.ignore_tls_errors = value,
                    cx,
                ),
                true,
            )
            .into_any_element()],
            Some(HELP_CUSTOM_CA),
            cx,
        )
        .when(ignoring, |this| {
            this.child(self.note(
                theme::error(),
                "Certificate checks are disabled for this profile",
                "Anyone on the network path can impersonate the server and capture your sign-in. Use this only to diagnose a server you trust, then turn it off.".to_string(),
            ))
        })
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
        let values: Vec<String> = options.iter().map(|(value, _)| value.clone()).collect();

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
                        let key_values = values.clone();
                        let click_value = value.clone();
                        let click_label = label.clone();
                        div()
                            .id(gpui::ElementId::named_usize(
                                "connection-gateway-choice",
                                index,
                            ))
                            .a11y_toggle(Role::RadioButton, click_label, active, true)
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
                            .on_key_down(cx.listener(
                                move |this, event: &KeyDownEvent, window, cx| {
                                    let keystroke = &event.keystroke;
                                    if keystroke.modifiers.control
                                        || keystroke.modifiers.alt
                                        || keystroke.modifiers.platform
                                        || keystroke.modifiers.function
                                    {
                                        return;
                                    }
                                    let Some(forward) = a11y::arrow_direction(&keystroke.key)
                                    else {
                                        return;
                                    };
                                    let Some(next) =
                                        a11y::adjacent_index(key_values.len(), index, forward)
                                    else {
                                        return;
                                    };
                                    if forward {
                                        window.focus_next(cx);
                                    } else {
                                        window.focus_prev(cx);
                                    }
                                    this.form.selected_gateway = key_values[next].clone();
                                    this.feedback = None;
                                    cx.stop_propagation();
                                    cx.notify();
                                },
                            ))
                            .on_click(cx.listener(move |this, event: &ClickEvent, window, cx| {
                                if matches!(event, ClickEvent::Mouse(_) | ClickEvent::Touch(_)) {
                                    window.blur(cx);
                                }
                                this.form.selected_gateway = click_value.clone();
                                this.feedback = None;
                                cx.notify();
                            }))
                            .into_any_element()
                    }),
            )
    }

    fn openconnect_card(&self, window: &Window, cx: &mut Context<Self>) -> Div {
        let csc = self.form.csc;
        let heading = match self.backend_scope_help() {
            Some(help) => ui::section_heading_with_help(
                "Tunnel options",
                "OpenConnect settings. Empty fields use the default.",
                self.help_control(vec![help], cx),
            ),
            None => ui::section_heading(
                "Tunnel options",
                "OpenConnect settings. Empty fields use the default.",
            ),
        };
        div()
            .flex()
            .flex_col()
            .child(heading)
            .child(ui::card(vec![
                ui::setting_row(
                    "MTU",
                    "MTU to request from the server, 576 to 9000.",
                    self.field_control(Field::Mtu, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "DPD interval",
                    "Check that the server is still reachable every N seconds.",
                    self.field_control(Field::DpdInterval, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Reconnect timeout",
                    "Stop reconnecting after N seconds.",
                    self.field_control(Field::ReconnectTimeout, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Disable DTLS",
                    "Use TLS only, without DTLS or ESP.",
                    self.toggle("openconnect-no-dtls", self.form.no_dtls, |this, value| this.form.no_dtls = value, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Disable IPv6",
                    "Do not request IPv6 connectivity.",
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
                    "Use the older login form some portals require.",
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
                    "Hostname reported to the server. Empty uses this machine's name.",
                    self.field_control(Field::LocalHostname, 220.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Tunnel interface",
                    "Name of the tunnel network interface. Empty lets gpclient choose.",
                    self.field_control(Field::Interface, 120.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "VPNC script",
                    "Script that sets routes and DNS. Must be in /etc/vpnc/ or a system vpnc-script. Empty uses the default.",
                    self.field_control(Field::VpncScript, 320.0, window, cx),
                    false,
                )
                .into_any_element(),
                ui::setting_row(
                    "Client-side checks (CSC)",
                    "Run the server's client-side checks.",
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
                    "More detailed output in Logs.",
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
                    "Advanced. Extra flags separated by spaces. Allowed: -v, -vv, -vvv, -q, --hidpi, --clean.",
                    self.field_control(Field::ExtraArgs, 320.0, window, cx),
                    true,
                )
                .into_any_element(),
            ]))
    }
}
