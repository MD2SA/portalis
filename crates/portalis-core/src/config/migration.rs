use super::*;

#[derive(Debug, Default)]
pub(super) struct Migration {
    pub(super) changed: bool,
    legacy_migrated: bool,
    legacy_discarded: Vec<&'static str>,
    pub(super) migrated_extra_args: usize,
    pub(super) dropped_extra_args: usize,
    dropped_profiles: usize,
    duplicate_profiles: usize,
    lost_profiles: bool,
}

impl Migration {
    pub(super) fn describe(&self) -> String {
        let mut notes = Vec::new();
        if self.legacy_migrated {
            notes.push("migrated legacy settings to server 'default'".to_string());
        }
        if !self.legacy_discarded.is_empty() {
            notes.push(format!(
                "ignored legacy {} because servers are defined",
                self.legacy_discarded.join("/")
            ));
        }
        if self.migrated_extra_args > 0 {
            notes.push(format!(
                "moved {} legacy extra argument(s) into connection options",
                self.migrated_extra_args
            ));
        }
        if self.dropped_extra_args > 0 {
            notes.push(format!(
                "dropped {} unsupported legacy extra argument(s)",
                self.dropped_extra_args
            ));
        }
        if self.dropped_profiles > 0 {
            notes.push(format!(
                "removed {} server(s) with an empty name",
                self.dropped_profiles
            ));
        }
        if self.duplicate_profiles > 0 {
            notes.push(format!(
                "removed {} duplicate server(s)",
                self.duplicate_profiles
            ));
        }
        if self.lost_profiles {
            notes.push("no usable servers remained".to_string());
        }
        if notes.is_empty() {
            "normalized config".to_string()
        } else {
            notes.join(". ")
        }
    }
}

fn parse_csc_mode(value: &str) -> Option<CscMode> {
    match value {
        "auto" => Some(CscMode::Auto),
        "yes" => Some(CscMode::Yes),
        "no" => Some(CscMode::No),
        _ => None,
    }
}

fn parse_client_os(value: &str) -> Option<ClientOs> {
    match value.to_ascii_lowercase().as_str() {
        "linux" => Some(ClientOs::Linux),
        "windows" => Some(ClientOs::Windows),
        "mac" | "macos" => Some(ClientOs::Mac),
        _ => None,
    }
}

fn parse_number_in_range(value: &str, range: (u32, u32)) -> Option<u32> {
    let number: u32 = value.parse().ok()?;
    (number >= range.0 && number <= range.1).then_some(number)
}

fn option_value_is_valid(apply: impl FnOnce(&mut ConnectionOptions)) -> bool {
    let mut probe = ConnectionOptions::default();
    apply(&mut probe);
    probe.validate().is_ok()
}

fn migrate_flag_value(
    options: &mut ConnectionOptions,
    client_os: &mut ClientOs,
    flag: &str,
    value: &str,
) -> bool {
    let value = value.trim();
    if value.is_empty() {
        return false;
    }
    match flag {
        "--local-hostname" => {
            if !option_value_is_valid(|probe| probe.local_hostname = value.to_string()) {
                return false;
            }
            options.local_hostname = value.to_string();
            true
        }
        "--interface" => {
            if !option_value_is_valid(|probe| probe.interface = value.to_string()) {
                return false;
            }
            options.interface = value.to_string();
            true
        }
        "--script" => {
            if !option_value_is_valid(|probe| probe.vpnc_script = value.to_string()) {
                return false;
            }
            options.vpnc_script = value.to_string();
            true
        }
        "--csc" => match parse_csc_mode(value) {
            Some(mode) => {
                options.csc = mode;
                true
            }
            None => false,
        },
        "--mtu" | "-m" => match parse_number_in_range(value, MTU_RANGE) {
            Some(parsed) => {
                options.mtu = Some(parsed);
                true
            }
            None => false,
        },
        "--force-dpd" => match parse_number_in_range(value, DPD_RANGE) {
            Some(parsed) => {
                options.dpd_interval = Some(parsed);
                true
            }
            None => false,
        },
        "--reconnect-timeout" => match parse_number_in_range(value, RECONNECT_RANGE) {
            Some(parsed) => {
                options.reconnect_timeout = Some(parsed);
                true
            }
            None => false,
        },
        "--os" => match parse_client_os(value) {
            Some(parsed) => {
                *client_os = parsed;
                true
            }
            None => false,
        },
        "--client-version" => {
            if !option_value_is_valid(|probe| probe.client_version = value.to_string()) {
                return false;
            }
            options.client_version = value.to_string();
            true
        }
        _ => false,
    }
}

#[derive(Debug, Default)]
struct ExtraArgMigration {
    migrated: usize,
    dropped: usize,
}

fn migrate_extra_args(
    options: &mut ConnectionOptions,
    client_os: &mut ClientOs,
) -> ExtraArgMigration {
    let legacy = std::mem::take(&mut options.extra_args);
    let mut remaining = Vec::new();
    let mut result = ExtraArgMigration::default();
    let mut iter = legacy.into_iter().peekable();
    while let Some(arg) = iter.next() {
        let migrated = match arg.as_str() {
            "--disable-ipv6" => {
                options.disable_ipv6 = true;
                true
            }
            "--no-xmlpost" => {
                options.no_xmlpost = true;
                true
            }
            "--no-dtls" => {
                options.no_dtls = true;
                true
            }
            "--ignore-tls-errors" => {
                options.ignore_tls_errors = true;
                true
            }
            "--fix-openssl" => {
                options.fix_openssl = true;
                true
            }
            "-v" => {
                options.verbose = true;
                true
            }
            "--local-hostname"
            | "--interface"
            | "--script"
            | "--csc"
            | "--mtu"
            | "-m"
            | "--force-dpd"
            | "--reconnect-timeout"
            | "--os"
            | "--client-version" => {
                let next_value = iter.peek().filter(|value| !value.starts_with('-')).cloned();
                match next_value {
                    Some(value) => {
                        iter.next();
                        migrate_flag_value(options, client_os, &arg, &value)
                    }
                    None => false,
                }
            }
            _ => {
                let split = arg.split_once('=').filter(|(flag, value)| {
                    !value.is_empty()
                        && matches!(
                            *flag,
                            "--local-hostname"
                                | "--interface"
                                | "--script"
                                | "--csc"
                                | "--mtu"
                                | "-m"
                                | "--force-dpd"
                                | "--reconnect-timeout"
                                | "--os"
                                | "--client-version"
                        )
                });
                match split {
                    Some((flag, value)) => migrate_flag_value(options, client_os, flag, value),
                    None => {
                        remaining.push(arg);
                        continue;
                    }
                }
            }
        };
        if migrated {
            result.migrated += 1;
        } else {
            result.dropped += 1;
        }
    }
    for arg in remaining {
        if validate_extra_arg(&arg).is_ok() {
            options.extra_args.push(arg);
        } else {
            result.dropped += 1;
        }
    }
    result
}

impl Config {
    fn legacy_fields(&self) -> Vec<&'static str> {
        let mut fields = Vec::new();
        if !self.legacy_portal.is_empty() {
            fields.push("portal");
        }
        if !self.legacy_username.is_empty() {
            fields.push("username");
        }
        if !self.legacy_backend.is_empty() {
            fields.push("backend");
        }
        fields
    }

    pub(super) fn migrate(&mut self) -> Migration {
        let mut report = Migration::default();
        let had_profiles = !self.profiles.is_empty();
        let legacy_fields = self.legacy_fields();

        if self.profiles.is_empty() && !legacy_fields.is_empty() {
            let backend = if self.legacy_backend.is_empty() {
                default_backend()
            } else {
                self.legacy_backend.clone()
            };
            self.profiles.push(Profile {
                name: "default".to_string(),
                portal: self.legacy_portal.clone(),
                gateway: String::new(),
                mode: ConnectMode::default(),
                client_os: ClientOs::default(),
                username: self.legacy_username.clone(),
                backend,
                options: ConnectionOptions::default(),
            });
            self.active = "default".to_string();
            self.no_profile = false;
            report.legacy_migrated = true;
            report.changed = true;
        } else if !self.profiles.is_empty() && !legacy_fields.is_empty() {
            report.legacy_discarded = legacy_fields;
            report.changed = true;
        }

        for profile in &mut self.profiles {
            let trimmed = profile.name.trim();
            if trimmed != profile.name {
                profile.name = trimmed.to_string();
                report.changed = true;
            }
        }

        let before = self.profiles.len();
        self.profiles.retain(|profile| !profile.name.is_empty());
        report.dropped_profiles = before - self.profiles.len();
        if report.dropped_profiles > 0 {
            report.changed = true;
        }
        if had_profiles && self.profiles.is_empty() {
            report.lost_profiles = true;
        }

        let before = self.profiles.len();
        let mut seen = HashSet::new();
        self.profiles
            .retain(|profile| seen.insert(profile.name.clone()));
        report.duplicate_profiles = before - self.profiles.len();
        if report.duplicate_profiles > 0 {
            report.changed = true;
        }

        if self.profiles.is_empty() {
            if !self.active.is_empty() {
                self.active.clear();
                report.changed = true;
            }
            if !self.no_profile {
                self.no_profile = true;
            }
        } else if !self
            .profiles
            .iter()
            .any(|profile| profile.name == self.active)
        {
            self.active = self.profiles[0].name.clone();
            report.changed = true;
        }

        for profile in &mut self.profiles {
            let migrated = migrate_extra_args(&mut profile.options, &mut profile.client_os);
            if migrated.migrated > 0 {
                report.migrated_extra_args += migrated.migrated;
                report.changed = true;
            }
            if migrated.dropped > 0 {
                report.dropped_extra_args += migrated.dropped;
                report.changed = true;
            }
        }
        if let Some(manual) = &mut self.manual {
            let migrated = migrate_extra_args(&mut manual.options, &mut manual.client_os);
            if migrated.migrated > 0 {
                report.migrated_extra_args += migrated.migrated;
                report.changed = true;
            }
            if migrated.dropped > 0 {
                report.dropped_extra_args += migrated.dropped;
                report.changed = true;
            }
        }

        self.legacy_portal.clear();
        self.legacy_username.clear();
        self.legacy_backend.clear();
        report
    }
}
