use std::time::Duration;

use serde_json::{Value, json};

use crate::settings::StreamStatus;

const GQL_URL: &str = "https://gql.twitch.tv/gql";
const TWITCH_WEB_CLIENT_ID: &str = "kimne78kx3ncx6brgo4mv6wki5h1ko";
const GQL_TIMEOUT: Duration = Duration::from_secs(10);
const MIN_CHANNEL_LEN: usize = 3;
const MAX_CHANNEL_LEN: usize = 25;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Channel(String);

impl Channel {
    pub fn parse(input: &str) -> Option<Self> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return None;
        }

        let candidate = extract_login(trimmed)?;
        if !is_valid_login(candidate) {
            return None;
        }

        Some(Self(candidate.to_ascii_lowercase()))
    }

    pub fn login(&self) -> &str {
        &self.0
    }

    pub fn url(&self) -> String {
        format!("https://www.twitch.tv/{}", self.0)
    }

    pub fn display_name(&self) -> String {
        let mut chars = self.0.chars();
        match chars.next() {
            Some(first) => {
                let mut out = String::with_capacity(self.0.len());
                out.push(first.to_ascii_uppercase());
                out.push_str(chars.as_str());
                out
            }
            None => String::new(),
        }
    }
}

fn extract_login(input: &str) -> Option<&str> {
    let without_scheme = strip_ascii_prefix(input, "https://")
        .or_else(|| strip_ascii_prefix(input, "http://"))
        .unwrap_or(input);

    let after_host = strip_ascii_prefix(without_scheme, "www.twitch.tv/")
        .or_else(|| strip_ascii_prefix(without_scheme, "m.twitch.tv/"))
        .or_else(|| strip_ascii_prefix(without_scheme, "twitch.tv/"));

    if let Some(path) = after_host {
        let path_no_query = path.split(['?', '#']).next().unwrap_or(path);
        let trimmed = path_no_query.trim_end_matches('/');
        if trimmed.is_empty() {
            return None;
        }
        let mut segments = trimmed.split('/');
        let login = segments.next()?;
        match segments.next() {
            None => Some(login),
            Some(second)
                if second.eq_ignore_ascii_case("dashboard") && segments.next().is_none() =>
            {
                Some(login)
            }
            Some(_) => None,
        }
    } else if input.contains("://") || input.contains('/') || input.contains('.') {
        None
    } else {
        Some(input)
    }
}

fn strip_ascii_prefix<'a>(text: &'a str, prefix: &str) -> Option<&'a str> {
    if text.len() < prefix.len() || !text.is_char_boundary(prefix.len()) {
        return None;
    }
    let (head, tail) = text.split_at(prefix.len());
    head.eq_ignore_ascii_case(prefix).then_some(tail)
}

fn is_valid_login(login: &str) -> bool {
    (MIN_CHANNEL_LEN..=MAX_CHANNEL_LEN).contains(&login.len())
        && login
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
}

pub fn build_gql_query(channels: &[Channel]) -> Option<String> {
    if channels.is_empty() {
        return None;
    }
    let fields: Vec<String> = channels
        .iter()
        .enumerate()
        .map(|(index, channel)| {
            format!(
                "u{index}: user(login: \"{}\") {{ stream {{ id type }} }}",
                channel.login()
            )
        })
        .collect();
    Some(format!("query {{ {} }}", fields.join(" ")))
}

pub fn parse_gql_response(body: &str, channels: &[Channel]) -> Result<Vec<StreamStatus>, String> {
    let root: Value = serde_json::from_str(body)
        .map_err(|err| format!("failed to parse Twitch GQL response: {err}"))?;

    if let Some(errors) = root.get("errors").and_then(Value::as_array)
        && !errors.is_empty()
    {
        log::warn!("Twitch GQL returned errors: {errors:?}");
    }

    let Some(data) = root.get("data").and_then(Value::as_object) else {
        let detail = root
            .get("errors")
            .map_or_else(|| "missing data object".to_owned(), ToString::to_string);
        return Err(format!("Twitch GQL response error: {detail}"));
    };

    let mut statuses = Vec::with_capacity(channels.len());
    for index in 0..channels.len() {
        let alias = format!("u{index}");
        let status = match data.get(&alias) {
            Some(Value::Object(user)) => match user.get("stream") {
                Some(Value::Null) => StreamStatus::Offline,
                Some(Value::Object(stream)) => match stream.get("type").and_then(Value::as_str) {
                    Some("live") => StreamStatus::Online,
                    Some(_) => StreamStatus::Offline,
                    None => StreamStatus::Unknown,
                },
                _ => StreamStatus::Unknown,
            },
            _ => StreamStatus::Unknown,
        };
        statuses.push(status);
    }

    Ok(statuses)
}

pub fn fetch_statuses(channels: &[Channel]) -> Result<Vec<(Channel, StreamStatus)>, String> {
    let Some(query) = build_gql_query(channels) else {
        return Ok(Vec::new());
    };

    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(GQL_TIMEOUT))
        .build()
        .into();

    let payload = json!({ "query": query }).to_string();

    let mut response = agent
        .post(GQL_URL)
        .header("Client-Id", TWITCH_WEB_CLIENT_ID)
        .header("Content-Type", "application/json")
        .send(payload.as_bytes())
        .map_err(|err| {
            log::warn!("Twitch GQL request failed: {err}");
            format!("Twitch status request failed: {err}")
        })?;

    let body = response.body_mut().read_to_string().map_err(|err| {
        log::warn!("failed reading Twitch GQL response body: {err}");
        format!("Failed reading Twitch status response: {err}")
    })?;

    let statuses = parse_gql_response(&body, channels).inspect_err(|err| {
        log::warn!("{err}");
    })?;

    Ok(channels.iter().cloned().zip(statuses).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_supported_channel_inputs_into_canonical_lowercase() {
        let valid = [
            ("summit1g", "summit1g"),
            ("Summit1G", "summit1g"),
            ("  shroud  ", "shroud"),
            ("xqc", "xqc"),
            ("123456", "123456"),
            ("abcdefghijklmnopqrstuvwxy", "abcdefghijklmnopqrstuvwxy"),
            ("twitch.tv/Summit1g", "summit1g"),
            ("www.twitch.tv/summit1g/", "summit1g"),
            ("https://twitch.tv/shroud", "shroud"),
            ("HTTP://WWW.TWITCH.TV/Pokimane/", "pokimane"),
            ("https://www.twitch.tv/summit1g/dashboard", "summit1g"),
            ("https://m.twitch.tv/monstercat?referrer=raid", "monstercat"),
        ];

        for (input, expected) in valid {
            let parsed = Channel::parse(input);
            assert_eq!(
                parsed.as_ref().map(Channel::login),
                Some(expected),
                "input: {input}"
            );
            assert_eq!(
                parsed.as_ref().map(Channel::url),
                Some(format!("https://www.twitch.tv/{expected}"))
            );
        }
    }

    #[test]
    fn rejects_invalid_channel_inputs() {
        let invalid = [
            "",
            "   ",
            "ab",
            "https://twitch.tv/ab",
            "abcdefghijklmnopqrstuvwxyz",
            "user-name",
            "user.name",
            "user@name",
            "https://youtube.com/summit1g",
            "https://twitch.com/summit1g",
            "https://www.twitch.tv/",
            "https://www.twitch.tv/shroud/videos",
        ];

        for input in invalid {
            assert_eq!(Channel::parse(input), None, "input: {input}");
        }
    }

    #[test]
    fn builds_single_batched_gql_query() -> Result<(), String> {
        assert_eq!(build_gql_query(&[]), None);
        let channels = [
            Channel::parse("Shroud").ok_or("parse shroud")?,
            Channel::parse("monstercat").ok_or("parse monstercat")?,
        ];
        let query = build_gql_query(&channels);
        assert_eq!(
            query.as_deref(),
            Some(
                "query { u0: user(login: \"shroud\") { stream { id type } } u1: user(login: \"monstercat\") { stream { id type } } }"
            )
        );
        Ok(())
    }

    #[test]
    fn parses_recorded_gql_statuses_including_missing_and_null_users() -> Result<(), String> {
        let channels = [
            Channel::parse("monstercat").ok_or("parse 0")?,
            Channel::parse("shroud").ok_or("parse 1")?,
            Channel::parse("nobody9999999").ok_or("parse 2")?,
            Channel::parse("missing_alias").ok_or("parse 3")?,
        ];
        let body = r#"{
            "data": {
                "u0": { "stream": { "id": "319843841254", "type": "live" } },
                "u1": { "stream": null },
                "u2": null
            },
            "extensions": { "durationMilliseconds": 27 }
        }"#;

        let statuses = parse_gql_response(body, &channels)?;
        assert_eq!(
            statuses,
            vec![
                StreamStatus::Online,
                StreamStatus::Offline,
                StreamStatus::Unknown,
                StreamStatus::Unknown,
            ]
        );
        Ok(())
    }

    #[test]
    fn reports_parse_and_missing_data_errors() -> Result<(), String> {
        let channels = [Channel::parse("shroud").ok_or("parse")?];
        assert!(parse_gql_response("not json", &channels).is_err());
        assert!(
            parse_gql_response(r#"{"errors":[{"message":"bad client id"}]}"#, &channels).is_err()
        );
        Ok(())
    }
}
