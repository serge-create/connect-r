use std::collections::HashMap;

use base64::engine::general_purpose::STANDARD as BASE64_STANDARD;
use base64::Engine;
use chrono::{DateTime, Utc};
use md5::{Digest, Md5};

use crate::api::{md5_bytes_hex, md5_hex};
use crate::error::ConnectError;

use super::SaslChallengeAction;

pub fn parse_jid_localpart(jid: &str) -> &str {
    let bare = jid.split('/').next().unwrap_or(jid);
    if let Some((local, _)) = bare.split_once('@') {
        local.trim()
    } else {
        bare.trim()
    }
}

pub fn parse_jid_resource(jid: &str) -> Option<&str> {
    jid.split_once('/')
        .map(|(_, res)| res.trim())
        .filter(|s| !s.is_empty())
}

pub fn xmpp_timestamp_to_iso(raw: Option<&str>) -> String {
    if let Some(val) = raw.map(str::trim).filter(|s| !s.is_empty()) {
        if let Ok(num) = val.parse::<i64>() {
            let dt = if num > 100_000_000_000 {
                DateTime::<Utc>::from_timestamp_millis(num)
            } else if num > 0 {
                DateTime::<Utc>::from_timestamp(num, 0)
            } else {
                None
            };
            if let Some(ts) = dt {
                return ts.format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string();
            }
        }
        if DateTime::parse_from_rfc3339(val).is_ok() {
            return val.to_string();
        }
    }
    Utc::now().format("%Y-%m-%dT%H:%M:%S%.6fZ").to_string()
}

pub fn xml_escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            c => out.push(c),
        }
    }
    out
}

fn quote_sasl_value(val: &str) -> String {
    let mut out = String::with_capacity(val.len() + 2);
    out.push('"');
    for ch in val.chars() {
        match ch {
            '"' | '\\' => {
                out.push('\\');
                out.push(ch);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

pub fn parse_digest_challenge(challenge: &str) -> HashMap<String, String> {
    let mut map = HashMap::new();
    let chars: Vec<char> = challenge.chars().collect();
    let mut i = 0;

    while i < chars.len() {
        while i < chars.len() && (chars[i].is_whitespace() || chars[i] == ',') {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }

        let key_start = i;
        while i < chars.len() && chars[i] != '=' && chars[i] != ',' {
            i += 1;
        }
        let key: String = chars[key_start..i].iter().collect();
        let key = key.trim().to_ascii_lowercase();
        if i >= chars.len() || chars[i] != '=' {
            continue;
        }
        i += 1; // skip '='

        while i < chars.len() && chars[i].is_whitespace() {
            i += 1;
        }

        let mut val = String::new();
        if i < chars.len() && chars[i] == '"' {
            i += 1; // skip opening '"'
            while i < chars.len() {
                if chars[i] == '\\' && i + 1 < chars.len() {
                    i += 1;
                    val.push(chars[i]);
                    i += 1;
                } else if chars[i] == '"' {
                    i += 1; // skip closing '"'
                    break;
                } else {
                    val.push(chars[i]);
                    i += 1;
                }
            }
            while i < chars.len() && chars[i] != ',' {
                i += 1;
            }
        } else {
            let val_start = i;
            while i < chars.len() && chars[i] != ',' {
                i += 1;
            }
            val = chars[val_start..i].iter().collect();
            val = val.trim().to_string();
        }

        if !key.is_empty() {
            map.insert(key, val);
        }
    }

    map
}

#[allow(clippy::too_many_arguments)]
pub fn build_digest_md5_response(
    username: &str,
    password: &str,
    realm: &str,
    nonce: &str,
    cnonce: &str,
    nc: &str,
    qop: &str,
    digest_uri: &str,
) -> String {
    let mut h0_hasher = Md5::new();
    h0_hasher.update(format!("{username}:{realm}:{password}").as_bytes());
    let h0 = h0_hasher.finalize();

    let mut a1 = Vec::with_capacity(16 + 2 + nonce.len() + cnonce.len());
    a1.extend_from_slice(&h0);
    a1.push(b':');
    a1.extend_from_slice(nonce.as_bytes());
    a1.push(b':');
    a1.extend_from_slice(cnonce.as_bytes());
    let ha1 = md5_bytes_hex(&a1);

    let ha2 = md5_hex(&format!("AUTHENTICATE:{digest_uri}"));
    md5_hex(&format!("{ha1}:{nonce}:{nc}:{cnonce}:{qop}:{ha2}"))
}

pub fn build_digest_md5_sasl_payload(
    username: &str,
    password: &str,
    domain: &str,
    challenge_b64: &str,
    cnonce: &str,
) -> Result<SaslChallengeAction, ConnectError> {
    let decoded_bytes = BASE64_STANDARD
        .decode(challenge_b64.trim().as_bytes())
        .map_err(|e| ConnectError::Deserialization(format!("SASL challenge base64: {e}")))?;
    let decoded = String::from_utf8(decoded_bytes)
        .map_err(|e| ConnectError::Deserialization(format!("SASL challenge utf8: {e}")))?;
    let params = parse_digest_challenge(&decoded);

    if params.contains_key("rspauth") && !params.contains_key("nonce") {
        return Ok(SaslChallengeAction::EmptyResponse);
    }

    let nonce = params
        .get("nonce")
        .filter(|s| !s.is_empty())
        .ok_or_else(|| ConnectError::Deserialization("SASL challenge missing nonce".to_string()))?;
    let realm = params
        .get("realm")
        .filter(|s| !s.is_empty())
        .map(String::as_str)
        .unwrap_or(domain);
    let qop = if let Some(qop_raw) = params.get("qop") {
        let supports_auth = qop_raw
            .split(',')
            .map(str::trim)
            .any(|v| v.eq_ignore_ascii_case("auth"));
        if !supports_auth {
            return Err(ConnectError::Deserialization(format!(
                "SASL challenge qop does not support auth: {qop_raw}"
            )));
        }
        "auth"
    } else {
        "auth"
    };
    let nc = "00000001";
    let digest_uri = format!("xmpp/{domain}");
    let response = build_digest_md5_response(
        username,
        password,
        realm,
        nonce,
        cnonce,
        nc,
        qop,
        &digest_uri,
    );

    let raw_response = format!(
        "username={},realm={},nonce={},cnonce={},nc={},qop={},digest-uri={},response={},charset=utf-8",
        quote_sasl_value(username),
        quote_sasl_value(realm),
        quote_sasl_value(nonce),
        quote_sasl_value(cnonce),
        nc,
        qop,
        quote_sasl_value(&digest_uri),
        response
    );
    Ok(SaslChallengeAction::Response(
        BASE64_STANDARD.encode(raw_response.as_bytes()),
    ))
}

