// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use chrono::{DateTime, Local, Utc};

pub(super) fn github_api_get_json<T: serde::de::DeserializeOwned>(
    agent: &ureq::Agent,
    url: &str,
) -> Result<T, String> {
    let response = github_api_request(agent, url)?;
    let text =
        crate::app::http_response_text(response.into_body()).map_err(|err| err.to_string())?;
    serde_json::from_str::<T>(&text).map_err(|err| err.to_string())
}

pub(super) fn github_api_get_json_optional<T: serde::de::DeserializeOwned>(
    agent: &ureq::Agent,
    url: &str,
) -> Result<Option<T>, String> {
    let response = match github_api_request(agent, url) {
        Ok(response) => response,
        Err(err) if err.contains("status code 404") => return Ok(None),
        Err(err) => return Err(err),
    };
    let text =
        crate::app::http_response_text(response.into_body()).map_err(|err| err.to_string())?;
    serde_json::from_str::<T>(&text)
        .map(Some)
        .map_err(|err| err.to_string())
}

fn github_api_request(
    agent: &ureq::Agent,
    url: &str,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let mut request = agent
        .get(crate::app::http_uri(url).map_err(|err| err.to_string())?)
        .header("User-Agent", "BIO-update-check")
        .header("Accept", "application/vnd.github+json");
    if let Some(token) = super::app_step2_update_github_auth::load_github_token() {
        request = request.header("Authorization", format!("Bearer {token}"));
    } else if let Some(err) = super::app_step2_update_github_auth::take_last_load_error() {
        return Err(format!("github auth load failed: {err}"));
    }
    let response = request
        .config()
        .http_status_as_error(false)
        .build()
        .call()
        .map_err(|err| err.to_string())?;
    let status = response.status();
    if status.is_client_error() || status.is_server_error() {
        return Err(format_github_status_error(url, status.as_u16(), &response));
    }
    Ok(response)
}

fn format_github_status_error(
    url: &str,
    code: u16,
    response: &ureq::http::Response<ureq::Body>,
) -> String {
    if code == 403
        && let Some(reset_text) = github_rate_limit_reset_text(response)
    {
        return format!("{url}: status code 403 (rate limit, resets at {reset_text})");
    }
    format!("{url}: status code {code}")
}

fn github_rate_limit_reset_text(response: &ureq::http::Response<ureq::Body>) -> Option<String> {
    let remaining = crate::app::http_header(response.headers(), "x-ratelimit-remaining")?.trim();
    if remaining != "0" {
        return None;
    }
    let reset = crate::app::http_header(response.headers(), "x-ratelimit-reset")?.trim();
    let reset_epoch = reset.parse::<i64>().ok()?;
    let dt_utc: DateTime<Utc> = DateTime::from_timestamp(reset_epoch, 0)?;
    let dt_local = dt_utc.with_timezone(&Local);
    Some(dt_local.format("%Y-%m-%d %H:%M local").to_string())
}
