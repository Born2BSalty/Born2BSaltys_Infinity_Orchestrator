// SPDX-License-Identifier: GPL-3.0-or-later
// Copyright (c) 2026 Born2BSalty

use std::io::{self, Read, Write};
use std::time::Duration;

use ureq::unversioned::resolver::DefaultResolver;
use ureq::unversioned::transport::{
    Buffers, ConnectionDetails, Connector, LazyBuffers, NextTimeout, TcpConnector, Transport,
    TransportAdapter,
};

use super::app_step2_update_check::{
    Step2PackageKind, Step2UpdateCheckOutcome, Step2UpdateCheckRequest,
};
use crate::parser::weidu_version::normalize_version_text;

pub(super) fn check_morpheus_mart_download_page(
    agent: &ureq::Agent,
    request: &Step2UpdateCheckRequest,
) -> Step2UpdateCheckOutcome {
    let response = match fetch_morpheus_mart_page(agent, request.source_url.trim()) {
        Ok(response) => response,
        Err(err) => return failed_morpheus_mart_outcome(request, &err),
    };
    let html = match crate::app::http_response_text(response.into_body()) {
        Ok(value) => value,
        Err(err) => return failed_morpheus_mart_outcome(request, &err.to_string()),
    };
    let Some(download_url) = morpheus_mart_download_url(&html) else {
        return failed_morpheus_mart_outcome(request, "morpheus-mart page has no download url");
    };
    let Some(asset_name) = filename_from_url(&download_url) else {
        return failed_morpheus_mart_outcome(request, "morpheus-mart download has no filename");
    };
    let Some(version) = version_from_filename(&asset_name) else {
        return failed_morpheus_mart_outcome(request, "morpheus-mart filename has no version");
    };
    let pin_overridden = version_override(request.requested_version.as_deref(), &version);
    Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: String::new(),
        tag: Some(version),
        source_ref: None,
        asset_name: Some(asset_name),
        asset_url: Some(force_dropbox_download(&download_url)),
        error: None,
        package_kind: Step2PackageKind::PageArchive,
        version_pin_overridden: pin_overridden,
        remote_file: None,
    }
}

fn version_override(requested: Option<&str>, current: &str) -> Option<String> {
    let req = requested?;
    if normalize_version_text(req) == normalize_version_text(current) {
        return None;
    }
    Some(req.to_string())
}

fn fetch_morpheus_mart_page(
    agent: &ureq::Agent,
    url: &str,
) -> Result<ureq::http::Response<ureq::Body>, String> {
    let uri = crate::app::http_uri(url).map_err(|err| err.to_string())?;
    match agent
        .get(uri.clone())
        .header("User-Agent", "BIO-update-check")
        .call()
    {
        Ok(response) => Ok(response),
        Err(err) if url.starts_with("https://") && err.to_string().contains("UnknownIssuer") => {
            let mut builder = native_tls::TlsConnector::builder();
            builder.danger_accept_invalid_certs(true);
            let connector = builder.build().map_err(|err| err.to_string())?;
            let config = crate::app::http_agent_config()
                .timeout_connect(Some(Duration::from_secs(10)))
                .timeout_per_read(Some(Duration::from_secs(20)))
                .build();
            let fallback = ureq::Agent::with_parts(
                config,
                TcpConnector::default().chain(MorpheusTlsConnector(connector)),
                DefaultResolver::default(),
            );
            fallback
                .get(uri)
                .header("User-Agent", "BIO-update-check")
                .call()
                .map_err(|err| err.to_string())
        }
        Err(err) => Err(err.to_string()),
    }
}

struct MorpheusTlsConnector(native_tls::TlsConnector);

impl std::fmt::Debug for MorpheusTlsConnector {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MorpheusTlsConnector")
            .finish_non_exhaustive()
    }
}

impl<In: Transport> Connector<In> for MorpheusTlsConnector {
    type Out = Box<dyn Transport>;

    fn connect(
        &self,
        details: &ConnectionDetails<'_>,
        chained: Option<In>,
    ) -> Result<Option<Self::Out>, ureq::Error> {
        let transport = chained.ok_or(ureq::Error::ConnectionFailed)?;
        if !details.needs_tls() || transport.is_tls() {
            return Ok(Some(transport.boxed()));
        }
        let domain = details.uri.host().ok_or(ureq::Error::HostNotFound)?;
        let domain = domain.trim_start_matches('[').trim_end_matches(']');
        let mut adapter = TransportAdapter::new(transport.boxed(), details.current_time.clone());
        adapter.set_timeout(details.timeout);
        let stream = self
            .0
            .connect(domain, adapter)
            .map_err(|error| match error {
                native_tls::HandshakeError::Failure(error) => io::Error::other(error),
                native_tls::HandshakeError::WouldBlock(_) => io::Error::new(
                    io::ErrorKind::WouldBlock,
                    "native TLS handshake was interrupted",
                ),
            })?;
        let buffers = LazyBuffers::new(
            details.config.input_buffer_size(),
            details.config.output_buffer_size(),
        );
        Ok(Some(MorpheusTlsTransport { stream, buffers }.boxed()))
    }
}

struct MorpheusTlsTransport {
    stream: native_tls::TlsStream<TransportAdapter>,
    buffers: LazyBuffers,
}

impl std::fmt::Debug for MorpheusTlsTransport {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("MorpheusTlsTransport")
            .finish_non_exhaustive()
    }
}

impl Transport for MorpheusTlsTransport {
    fn buffers(&mut self) -> &mut dyn Buffers {
        &mut self.buffers
    }

    fn transmit_output(&mut self, amount: usize, timeout: NextTimeout) -> Result<(), ureq::Error> {
        self.stream.get_mut().set_timeout(timeout);
        self.stream.write_all(&self.buffers.output()[..amount])?;
        Ok(())
    }

    fn await_input(&mut self, timeout: NextTimeout) -> Result<bool, ureq::Error> {
        self.stream.get_mut().set_timeout(timeout);
        let amount = self.stream.read(self.buffers.input_append_buf())?;
        self.buffers.input_appended(amount);
        Ok(amount > 0)
    }

    fn is_open(&mut self) -> bool {
        self.stream.get_mut().get_mut().is_open()
    }

    fn is_tls(&self) -> bool {
        true
    }
}

fn failed_morpheus_mart_outcome(
    request: &Step2UpdateCheckRequest,
    error: &str,
) -> Step2UpdateCheckOutcome {
    Step2UpdateCheckOutcome {
        game_tab: request.game_tab.clone(),
        tp_file: request.tp_file.clone(),
        label: request.label.clone(),
        source_id: request.source_id.clone(),
        source_url: request.source_url.clone(),
        tag: None,
        source_ref: None,
        asset_name: None,
        asset_url: None,
        error: Some(error.to_string()),
        package_kind: Step2PackageKind::PageArchive,
        version_pin_overridden: None,
        remote_file: None,
    }
}

fn morpheus_mart_download_url(html: &str) -> Option<String> {
    let label = html.find(">Download<")?;
    let anchor = &html[..label];
    let start = anchor.rfind("<a ")?;
    let href = anchor[start..].find("href=")? + start;
    let tail = html[href + "href=".len()..].trim_start();
    let quote = tail.chars().next()?;
    if quote != '"' && quote != '\'' {
        return None;
    }
    let tail = &tail[quote.len_utf8()..];
    let end = tail.find(quote)?;
    let value = tail[..end].trim();
    if value.is_empty() {
        None
    } else {
        Some(html_entity_decode_basic(value))
    }
}

fn filename_from_url(url: &str) -> Option<String> {
    let path = url.split('?').next().unwrap_or(url);
    let name = path.rsplit('/').next()?.trim();
    if name.is_empty() {
        None
    } else {
        Some(name.to_string())
    }
}

pub(crate) fn version_from_filename(name: &str) -> Option<String> {
    let stem = name
        .trim()
        .strip_suffix(".zip")
        .or_else(|| name.trim().strip_suffix(".7z"))
        .or_else(|| name.trim().strip_suffix(".rar"))
        .unwrap_or_else(|| name.trim());
    let version = stem.rsplit_once('-')?.1.trim();
    if version.is_empty() {
        None
    } else {
        Some(
            version
                .trim_start_matches('v')
                .trim_start_matches('V')
                .to_string(),
        )
    }
}

fn force_dropbox_download(url: &str) -> String {
    if url.contains("dl=0") {
        url.replacen("dl=0", "dl=1", 1)
    } else if url.contains("dl=1") {
        url.to_string()
    } else if url.contains('?') {
        format!("{url}&dl=1")
    } else {
        format!("{url}?dl=1")
    }
}

fn html_entity_decode_basic(value: &str) -> String {
    value
        .replace("&amp;", "&")
        .replace("&#038;", "&")
        .replace("&quot;", "\"")
        .replace("&#8217;", "'")
}

#[cfg(test)]
mod tests {
    use super::version_override;

    #[test]
    fn mismatch_returns_the_requested_version() {
        let result = version_override(Some("6.5.5"), "6.5.6");
        assert_eq!(result, Some("6.5.5".to_string()));
    }

    #[test]
    fn match_returns_none() {
        let result = version_override(Some("6.5.6"), "6.5.6");
        assert_eq!(result, None);
    }

    #[test]
    fn no_pin_returns_none() {
        let result = version_override(None, "6.5.6");
        assert_eq!(result, None);
    }

    #[test]
    fn normalized_match_with_v_prefix_returns_none() {
        let result = version_override(Some("v6.5.6"), "6.5.6");
        assert_eq!(result, None);
    }
}
