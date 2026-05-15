use crate::config::Config;
use anyhow::{Context, Result};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use std::fs;

#[derive(Serialize)]
struct UpdateCheckRequest {
    current_version: String,
    hardware: String,
}

#[derive(Deserialize, Debug)]
pub struct UpdateCheckResponse {
    pub update_available: bool,
}

pub struct OtaClient {
    client: Client,
    server_url: String,
}

impl OtaClient {
    pub fn new(config: &Config) -> Result<Self> {
        let ca_cert = fs::read(&config.ca_cert_path).context("Could not read CA cert")?;
        let ca_cert = reqwest::Certificate::from_pem(&ca_cert).context("Could not parse CA cert")?;

        let mut identity_pem = fs::read(&config.cert_path).context("Could not read device cert")?;
        let key = fs::read(&config.key_path).context("Could not read device key")?;
        identity_pem.extend_from_slice(&key);
        let identity = reqwest::Identity::from_pem(&identity_pem)
            .context("Could not build client identity")?;

        let client = Client::builder()
            .add_root_certificate(ca_cert)
            .identity(identity)
            .https_only(true)
            .build()
            .context("Could not build HTTP client")?;

        Ok(OtaClient {
            client,
            server_url: config.server_url.clone(),
        })
    }

    pub async fn download_artifact(&self, filename: &str) -> Result<Vec<u8>> {
        let url = format!("{}/artifacts/{}", self.server_url, filename);

        let response = self
            .client
            .get(&url)
            .send()
            .await
            .context(format!("Failed to download {}", filename))?;

        if !response.status().is_success() {
            anyhow::bail!(
                "Server returned error downloading {}: {}",
                filename,
                response.status()
            );
        }

        let bytes = response
            .bytes()
            .await
            .context(format!("Could not read {} body", filename))?;

        Ok(bytes.to_vec())
    }

    pub async fn check_update(&self, version: &str, hardware: &str) -> Result<UpdateCheckResponse> {
        let url = format!("{}/v1/check-update", self.server_url);
        let body = UpdateCheckRequest {
            current_version: version.to_string(),
            hardware: hardware.to_string(),
        };

        let response = self
            .client
            .post(&url)
            .json(&body)
            .send()
            .await
            .context("Failed to reach server")?;

        if !response.status().is_success() {
            anyhow::bail!("Server returned error: {}", response.status());
        }

        response
            .json::<UpdateCheckResponse>()
            .await
            .context("Could not parse server response")
    }

    pub async fn fetch_metadata(&self, name: &str) -> Result<String> {
        let url = format!("{}/metadata/{}", self.server_url, name);

        let response = self
            .client
            .get(&url)
            .send()
            .await
            .context(format!("Failed to fetch {}", name))?;

        if !response.status().is_success() {
            anyhow::bail!(
                "Server returned error fetching {}: {}",
                name,
                response.status()
            );
        }

        response
            .text()
            .await
            .context(format!("Could not read {} body", name))
    }
}
