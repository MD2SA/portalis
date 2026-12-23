use super::*;

impl SettingsView {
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
}
