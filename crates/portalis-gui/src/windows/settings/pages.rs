use super::*;

impl SettingsView {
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
                        self.field_control(Field::Username, 300.0, window, cx),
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
