//! Best-effort secret redaction for log text that leaves the app (export,
//! Copy all).
//!
//! GlobalProtect logs can contain the values that let someone resume a
//! session: `prelogin-cookie`, `portal-userauthcookie`, `authcookie`, SAML
//! responses, passwords and HTTP `Authorization` / `Cookie` headers. The
//! redactor replaces the *value* after any key whose name looks sensitive and
//! keeps the key, so the exported log still shows that the field was present.
//!
//! It is deliberately dependency-free and conservative: when in doubt it
//! over-redacts a value rather than leaking it.

/// Replacement for every redacted value.
pub const REDACTED: &str = "[REDACTED]";

/// Substrings that mark a key as sensitive (matched case-insensitively against
/// the whole key token, so `portal-userauthcookie`, `user_password` and
/// `X-Auth-Token` are all covered).
const SENSITIVE_KEY_PARTS: &[&str] = &[
    "cookie",
    "password",
    "passwd",
    "passphrase",
    "token",
    "secret",
    "authorization",
    "samlresponse",
    "saml-response",
    "saml_response",
    "session-id",
    "sessionid",
    "session_id",
    "api-key",
    "api_key",
    "apikey",
    "private-key",
];

/// Header-style keys whose unquoted value runs to the end of the line
/// (`Authorization: Bearer abc`, `Cookie: a=1; b=2`).
const LINE_VALUE_KEYS: &[&str] = &[
    "authorization",
    "proxy-authorization",
    "cookie",
    "set-cookie",
];

/// Redact every line of `text`, keeping line structure.
pub fn redact(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for (index, line) in text.split('\n').enumerate() {
        if index > 0 {
            out.push('\n');
        }
        out.push_str(&redact_line(line));
    }
    out
}

fn is_key_char(ch: char) -> bool {
    ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' || ch == '.'
}

fn is_sensitive_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    SENSITIVE_KEY_PARTS.iter().any(|part| lower.contains(part))
}

fn is_line_value_key(key: &str) -> bool {
    let lower = key.to_ascii_lowercase();
    LINE_VALUE_KEYS.contains(&lower.as_str())
}

/// Redact one line. Recognised shapes, for any sensitive key `k`:
///
/// * `k=value`, `k: value`, `"k":"value"`, `'k': 'value'` (JSON, query
///   strings, form bodies, `key=value` logs);
/// * `--k value` / `--k=value` command-line flags;
/// * `Authorization: ...` / `Cookie: ...` header lines (rest of line);
/// * a bare `Bearer <token>` / `Basic <token>` credential.
pub fn redact_line(line: &str) -> String {
    let chars: Vec<char> = line.chars().collect();
    let mut out = String::with_capacity(line.len());
    let mut i = 0;

    while i < chars.len() {
        let ch = chars[i];
        let at_token_start = i == 0 || !is_key_char(chars[i - 1]);
        if !(at_token_start && is_key_char(ch)) {
            out.push(ch);
            i += 1;
            continue;
        }

        // Read a whole key-like token.
        let start = i;
        while i < chars.len() && is_key_char(chars[i]) {
            i += 1;
        }
        let key: String = chars[start..i].iter().collect();
        out.push_str(&key);

        if key.eq_ignore_ascii_case("bearer") || key.eq_ignore_ascii_case("basic") {
            // `Bearer <credential>`: redact the following word.
            let mut j = i;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
            let value_start = j;
            while j < chars.len() && !chars[j].is_whitespace() && !matches!(chars[j], '"' | '\'') {
                j += 1;
            }
            if j > value_start && j - value_start >= 8 {
                out.extend(&chars[i..value_start]);
                out.push_str(REDACTED);
                i = j;
            }
            continue;
        }

        if !is_sensitive_key(&key) {
            continue;
        }

        let is_flag = key.starts_with("--");
        let mut j = i;
        // Closing quote of a quoted key: `"prelogin-cookie":`.
        if j < chars.len() && matches!(chars[j], '"' | '\'') {
            j += 1;
        }
        while j < chars.len() && chars[j] == ' ' {
            j += 1;
        }
        let separator = chars.get(j).copied();
        let has_separator = matches!(separator, Some('=') | Some(':'));
        if has_separator {
            j += 1;
            while j < chars.len() && chars[j] == ' ' {
                j += 1;
            }
        } else if !(is_flag && j > i && j < chars.len() && chars[j] != '-') {
            // Not `key=`, `key:` or `--key value`: just a word.
            continue;
        }

        if j >= chars.len() {
            continue;
        }
        out.extend(&chars[i..j]);

        if let Some(quote) = chars.get(j).copied().filter(|ch| matches!(ch, '"' | '\'')) {
            // Quoted value: redact up to the matching quote.
            out.push(quote);
            let mut k = j + 1;
            while k < chars.len() && chars[k] != quote {
                if chars[k] == '\\' {
                    k += 1;
                }
                k += 1;
            }
            out.push_str(REDACTED);
            i = k.min(chars.len());
            continue;
        }

        if separator == Some(':') && is_line_value_key(&key) {
            out.push_str(REDACTED);
            i = chars.len();
            continue;
        }

        let mut k = j;
        while k < chars.len()
            && !chars[k].is_whitespace()
            && !matches!(
                chars[k],
                '&' | ';' | ',' | '"' | '\'' | '}' | ')' | ']' | '>'
            )
        {
            k += 1;
        }
        if k > j {
            out.push_str(REDACTED);
        }
        i = k;
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn redacts_globalprotect_cookies_in_query_strings_and_json() {
        assert_eq!(
            redact_line("POST /ssl-vpn/login.esp?user=alice&prelogin-cookie=AbC123xyz&ok=1"),
            "POST /ssl-vpn/login.esp?user=alice&prelogin-cookie=[REDACTED]&ok=1"
        );
        assert_eq!(
            redact_line(r#"{"portal-userauthcookie":"deadbeef==","user":"alice"}"#),
            r#"{"portal-userauthcookie":"[REDACTED]","user":"alice"}"#
        );
        assert_eq!(
            redact_line("authcookie: 0123456789abcdef"),
            "authcookie: [REDACTED]"
        );
        assert_eq!(
            redact_line("portal-prelogonuserauthcookie=empty; next"),
            "portal-prelogonuserauthcookie=[REDACTED]; next"
        );
    }

    #[test]
    fn redacts_passwords_tokens_and_flags() {
        assert_eq!(
            redact_line("password=hunter2 user=bob"),
            "password=[REDACTED] user=bob"
        );
        assert_eq!(
            redact_line("login with --cookie s3cr3t-value --os Linux"),
            "login with --cookie [REDACTED] --os Linux"
        );
        assert_eq!(
            redact_line("access_token: 'eyJhbGciOi.payload.sig'"),
            "access_token: '[REDACTED]'"
        );
        assert_eq!(
            redact_line("SAMLResponse=PHNhbWw+Li4u&RelayState=x"),
            "SAMLResponse=[REDACTED]&RelayState=x"
        );
    }

    #[test]
    fn redacts_header_lines_to_the_end() {
        assert_eq!(
            redact_line("Authorization: Bearer abc.def.ghi"),
            "Authorization: [REDACTED]"
        );
        assert_eq!(
            redact_line("  Cookie: SESSID=1; portal=2"),
            "  Cookie: [REDACTED]"
        );
        assert_eq!(
            redact_line("set-cookie: PHPSESSID=abc; Path=/"),
            "set-cookie: [REDACTED]"
        );
        assert_eq!(
            redact_line("sent header bearer abcdefghijkl to gateway"),
            "sent header bearer [REDACTED] to gateway"
        );
    }

    #[test]
    fn leaves_ordinary_lines_untouched() {
        for line in [
            "Connected to vpn.example.com (10.0.0.1)",
            "Cookie expired, please sign in again",
            "password required to connect",
            "--cookie-on-stdin --os Linux",
            "",
            "state: Connected",
        ] {
            assert_eq!(redact_line(line), line, "{line}");
        }
    }

    #[test]
    fn multiline_text_keeps_structure() {
        let text = "one\npassword=x1\n\nthree";
        assert_eq!(redact(text), "one\npassword=[REDACTED]\n\nthree");
    }

    #[test]
    fn handles_non_ascii_without_panicking() {
        assert_eq!(
            redact_line("ünïcødé token=ä€ß rest"),
            "ünïcødé token=[REDACTED] rest"
        );
        assert_eq!(redact_line("token="), "token=");
        assert_eq!(redact_line("token=\"unterminated"), "token=\"[REDACTED]");
    }
}
