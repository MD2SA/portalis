use std::sync::OnceLock;

use serde::Deserialize;

use crate::config::{normalize_server, AuthMethod, ConnectMode, Profile};

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Organisation {
    pub name: String,
    pub country: String,
    pub address: String,
    pub mode: ConnectMode,
    #[serde(rename = "sign-in")]
    pub sign_in: AuthMethod,
    #[serde(default)]
    pub aliases: Vec<String>,
    pub source: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct OrganisationFile {
    organisations: Vec<Organisation>,
}

impl Organisation {
    pub fn apply_to_profile(&self, profile: &mut Profile) {
        let address = normalize_server(&self.address);
        profile.mode = self.mode;
        profile.portal.clear();
        profile.gateway.clear();
        match self.mode {
            ConnectMode::Portal => profile.portal = address,
            ConnectMode::Gateway => profile.gateway = address,
        }
        profile.options.auth_method = self.sign_in;
    }
}

fn load() -> Vec<Organisation> {
    let file: OrganisationFile = toml::from_str(include_str!("organisations.toml"))
        .expect("embedded organisations.toml must parse");
    file.organisations
}

pub fn all() -> &'static [Organisation] {
    static ALL: OnceLock<Vec<Organisation>> = OnceLock::new();
    ALL.get_or_init(load).as_slice()
}

pub fn search(query: &str) -> Vec<&'static Organisation> {
    let folded = fold(query);
    let terms: Vec<&str> = folded.split_whitespace().collect();
    all()
        .iter()
        .filter(|organisation| {
            if terms.is_empty() {
                return true;
            }
            let name = fold(&organisation.name);
            let country = fold(&organisation.country);
            let address = fold(&organisation.address);
            let aliases: Vec<String> = organisation
                .aliases
                .iter()
                .map(|alias| fold(alias))
                .collect();
            terms.iter().all(|term| {
                name.contains(term)
                    || country.contains(term)
                    || address.contains(term)
                    || aliases.iter().any(|alias| alias.contains(term))
            })
        })
        .collect()
}

fn fold(value: &str) -> String {
    let mut folded = String::with_capacity(value.len());
    for ch in value.chars() {
        if ('\u{0300}'..='\u{036f}').contains(&ch) {
            continue;
        }
        for lower in ch.to_lowercase() {
            folded.push(fold_char(lower));
        }
    }
    folded
}

fn fold_char(ch: char) -> char {
    match ch {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' | 'ā' | 'ă' | 'ą' => 'a',
        'ç' | 'ć' | 'ĉ' | 'ċ' | 'č' => 'c',
        'ď' | 'đ' => 'd',
        'é' | 'è' | 'ê' | 'ë' | 'ē' | 'ĕ' | 'ė' | 'ę' | 'ě' => 'e',
        'ğ' => 'g',
        'í' | 'ì' | 'î' | 'ï' | 'ĩ' | 'ī' | 'ĭ' | 'į' | 'ı' => 'i',
        'ķ' => 'k',
        'ĺ' | 'ļ' | 'ľ' | 'ł' => 'l',
        'ñ' | 'ń' | 'ņ' | 'ň' => 'n',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' | 'ō' | 'ŏ' | 'ő' => 'o',
        'ŕ' | 'ŗ' | 'ř' => 'r',
        'ś' | 'ŝ' | 'ş' | 'š' => 's',
        'ţ' | 'ť' => 't',
        'ú' | 'ù' | 'û' | 'ü' | 'ũ' | 'ū' | 'ŭ' | 'ů' | 'ų' | 'ű' => 'u',
        'ý' | 'ÿ' | 'ŷ' => 'y',
        'ź' | 'ż' | 'ž' => 'z',
        other => other,
    }
}

#[cfg(test)]
mod tests;
