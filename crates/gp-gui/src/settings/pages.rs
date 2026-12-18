use super::*;

impl SettingsView {
    pub(super) fn general_page(&self) -> Div {
        div().flex().flex_col().gap(px(22.0)).child(
            div()
                .flex()
                .flex_col()
                .child(ui::section_heading(
                    "Desktop preferences",
                    "Log level, log viewer and export.",
                ))
                .child(ui::card(vec![ui::setting_row(
                    "Diagnostics",
                    "Log level, log viewer and export live with the Logs page.",
                    ui::coming_pill("Next wave"),
                    true,
                )
                .into_any_element()])),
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
                        "Edits save to the same config file the TUI reads.",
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
                                    .child("Saved to the same config as the TUI"),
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

    pub(super) fn coming_page(
        &self,
        glyph: &'static str,
        title: &'static str,
        description: &'static str,
        planned: &[(&'static str, &'static str)],
        note: &'static str,
    ) -> Div {
        let last = planned.len().saturating_sub(1);
        let rows: Vec<gpui::AnyElement> = planned
            .iter()
            .enumerate()
            .map(|(index, (row_title, row_description))| {
                ui::setting_row(
                    row_title,
                    row_description,
                    ui::coming_pill("Planned"),
                    index == last,
                )
                .into_any_element()
            })
            .collect();

        div()
            .flex()
            .flex_col()
            .gap(px(22.0))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(ui::section_heading(title, description))
                    .child(
                        div()
                            .w_full()
                            .overflow_hidden()
                            .rounded(px(12.0))
                            .border_1()
                            .border_color(theme::border())
                            .bg(theme::surface())
                            .child(
                                div()
                                    .p(px(20.0))
                                    .flex()
                                    .items_start()
                                    .gap(px(14.0))
                                    .border_b_1()
                                    .border_color(theme::divider())
                                    .child(
                                        div()
                                            .size(px(44.0))
                                            .flex_none()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .rounded(px(11.0))
                                            .border_1()
                                            .border_color(theme::accent_line())
                                            .bg(theme::accent_soft())
                                            .child(ui::icon(glyph, 22.0, theme::accent())),
                                    )
                                    .child(
                                        div()
                                            .flex()
                                            .flex_col()
                                            .flex_1()
                                            .gap(px(5.0))
                                            .child(
                                                div()
                                                    .text_size(px(15.0))
                                                    .font_weight(gpui::FontWeight::SEMIBOLD)
                                                    .text_color(theme::text())
                                                    .child("Coming in the next GPUI wave"),
                                            )
                                            .child(
                                                div()
                                                    .text_size(px(11.5))
                                                    .line_height(px(17.0))
                                                    .text_color(theme::muted())
                                                    .child(note),
                                            ),
                                    ),
                            )
                            .children(rows),
                    ),
            )
            .child(
                div()
                    .rounded(px(10.0))
                    .border_1()
                    .border_color(theme::border())
                    .bg(theme::surface())
                    .p(px(14.0))
                    .flex()
                    .items_start()
                    .gap(px(10.0))
                    .child(ui::icon("icons/clock.svg", 16.0, theme::muted()))
                    .child(
                        div()
                            .text_size(px(11.0))
                            .line_height(px(16.0))
                            .text_color(theme::muted())
                            .child(
                                "Until then, use the existing TUI for this category. No mock controls are shown here.",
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
        self.editable_page(
            (
                "Client identity",
                "Passed to both gpauth and gpclient for the current profile.",
            ),
            vec![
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
            ],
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
                "Anyone between you and the server can impersonate the portal or gateway and capture your sign-in. Only use this to diagnose a known server, and turn it off afterwards. gpclient also needs this flag before its connect subcommand, so a sudoers rule limited to \"gpclient connect *\" no longer matches and sudo asks for your password.".to_string(),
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
                    "Extra arguments",
                    "More gpclient connect options, separated by spaces. Each must start with '-'; write values as --option=value. Passed directly, never through a shell.",
                    self.field_control(Field::ExtraArgs, 320.0, window, cx),
                    true,
                )
                .into_any_element(),
            ]))
    }
}
