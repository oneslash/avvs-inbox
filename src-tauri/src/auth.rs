use std::collections::BTreeMap;
use std::error::Error as StdError;
use std::fs;
use std::path::PathBuf;
use std::process::Command;

use anyhow::{Context, Result};
use aws_config::BehaviorVersion;
use aws_sdk_sts::error::{DisplayErrorContext, SdkError as StsSdkError};
use aws_sdk_sts::operation::get_caller_identity::GetCallerIdentityError;
use aws_sdk_sts::Client as StsClient;
use aws_types::region::Region;
use configparser::ini::Ini;
use regex::Regex;

use crate::models::{ActiveProfile, AwsAuthType, AwsProfile, LoginResult};
use crate::utils::now_rfc3339;

const STS_FALLBACK_REGION: &str = "us-east-1";

#[derive(Debug, Default, Clone)]
struct ProfileInfo {
    default_region: Option<String>,
    has_sso: bool,
    has_assume_role: bool,
    has_static_creds: bool,
}

fn aws_config_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".aws/config"))
}

fn aws_credentials_path() -> Option<PathBuf> {
    std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".aws/credentials"))
}

fn section_to_profile_name(section: &str, from_config_file: bool) -> Option<String> {
    let trimmed = section.trim();
    if from_config_file {
        if trimmed == "default" {
            return Some("default".to_string());
        }
        if let Some(rest) = trimmed.strip_prefix("profile ") {
            let name = rest.trim();
            if !name.is_empty() {
                return Some(name.to_string());
            }
        }
        None
    } else if !trimmed.is_empty() {
        Some(trimmed.to_string())
    } else {
        None
    }
}

fn parse_ini(path: &PathBuf) -> Result<Option<Ini>> {
    if !path.exists() {
        return Ok(None);
    }

    let metadata =
        fs::metadata(path).with_context(|| format!("failed to stat {}", path.display()))?;
    if !metadata.is_file() {
        return Ok(None);
    }

    let mut ini = Ini::new();
    ini.load(path.to_string_lossy().as_ref())
        .map_err(|err| anyhow::anyhow!(err))
        .with_context(|| format!("failed to parse {}", path.display()))?;
    Ok(Some(ini))
}

pub fn list_profiles() -> Result<Vec<AwsProfile>> {
    let mut profiles: BTreeMap<String, ProfileInfo> = BTreeMap::new();

    if let Some(path) = aws_config_path() {
        if let Some(ini) = parse_ini(&path)? {
            for (section, props) in ini.get_map_ref() {
                let Some(name) = section_to_profile_name(section, true) else {
                    continue;
                };
                let entry = profiles.entry(name).or_default();
                entry.default_region = props
                    .get("region")
                    .and_then(|value| value.clone())
                    .or_else(|| entry.default_region.clone());

                if props
                    .get("sso_start_url")
                    .and_then(|v| v.as_ref())
                    .is_some()
                    || props.get("sso_session").and_then(|v| v.as_ref()).is_some()
                {
                    entry.has_sso = true;
                }
                if props.get("role_arn").and_then(|v| v.as_ref()).is_some() {
                    entry.has_assume_role = true;
                }
            }
        }
    }

    if let Some(path) = aws_credentials_path() {
        if let Some(ini) = parse_ini(&path)? {
            for (section, props) in ini.get_map_ref() {
                let Some(name) = section_to_profile_name(section, false) else {
                    continue;
                };
                let entry = profiles.entry(name).or_default();
                if props
                    .get("aws_access_key_id")
                    .and_then(|v| v.as_ref())
                    .is_some()
                    || props
                        .get("aws_secret_access_key")
                        .and_then(|v| v.as_ref())
                        .is_some()
                {
                    entry.has_static_creds = true;
                }
            }
        }
    }

    let output = profiles
        .into_iter()
        .map(|(name, info)| {
            let auth_type = if info.has_sso {
                AwsAuthType::Sso
            } else if info.has_assume_role {
                AwsAuthType::AssumeRole
            } else {
                AwsAuthType::Static
            };

            AwsProfile {
                name,
                auth_type,
                default_region: info.default_region,
            }
        })
        .collect::<Vec<_>>();

    Ok(output)
}

pub fn ensure_safe_profile_name(profile_name: &str) -> Result<()> {
    let regex = Regex::new(r"^[A-Za-z0-9._@/:-]+$").expect("valid profile name regex");
    if !regex.is_match(profile_name) {
        anyhow::bail!("profile name contains unsupported characters");
    }
    Ok(())
}

pub async fn load_sdk_config(profile_name: &str, region: &str) -> aws_types::sdk_config::SdkConfig {
    aws_config::defaults(BehaviorVersion::latest())
        .profile_name(profile_name)
        .region(Region::new(region.to_string()))
        .load()
        .await
}

pub async fn validate_profile_identity(
    profile_name: &str,
    default_region: Option<String>,
) -> Result<ActiveProfile> {
    ensure_safe_profile_name(profile_name)?;
    let mut regions_to_try = Vec::new();
    if let Some(region) = default_region
        .as_deref()
        .map(str::trim)
        .filter(|region| !region.is_empty())
        .map(str::to_string)
    {
        regions_to_try.push(region);
    }
    if !regions_to_try
        .iter()
        .any(|region| region == STS_FALLBACK_REGION)
    {
        regions_to_try.push(STS_FALLBACK_REGION.to_string());
    }

    let mut errors = Vec::new();
    for region in regions_to_try {
        let sdk_config = load_sdk_config(profile_name, &region).await;
        let sts = StsClient::new(&sdk_config);
        match sts.get_caller_identity().send().await {
            Ok(identity) => {
                let account_id = identity
                    .account()
                    .map(str::to_string)
                    .ok_or_else(|| anyhow::anyhow!("missing account id in caller identity"))?;
                let arn = identity
                    .arn()
                    .map(str::to_string)
                    .ok_or_else(|| anyhow::anyhow!("missing arn in caller identity"))?;
                return Ok(ActiveProfile {
                    profile_name: profile_name.to_string(),
                    account_id,
                    arn,
                    default_region: Some(region),
                    validated_at: now_rfc3339(),
                });
            }
            Err(err) => errors.push(format!("region {region}: {}", format_sts_error(&err))),
        }
    }

    anyhow::bail!(
        "failed to call sts:GetCallerIdentity after trying configured and fallback regions. {}",
        errors.join(" | ")
    )
}

fn format_sts_error(err: &StsSdkError<GetCallerIdentityError>) -> String {
    let mut details = vec![DisplayErrorContext(err).to_string()];

    if let Some(source) = err.source() {
        details.push(format!("source: {}", format_error_chain(source)));
    }

    if let StsSdkError::DispatchFailure(dispatch) = err {
        if let Some(connector) = dispatch.as_connector_error() {
            let kind = if connector.is_timeout() {
                "timeout"
            } else if connector.is_io() {
                "io"
            } else if connector.is_user() {
                "user"
            } else {
                "other"
            };
            details.push(format!("connector_kind={kind}"));
            details.push(format!("connector={connector}"));
            details.push(format!("connector_debug={connector:?}"));
        }
    }

    details.join(" | ")
}

fn format_error_chain(err: &dyn StdError) -> String {
    let mut parts = vec![err.to_string()];
    let mut current = err.source();
    while let Some(source) = current {
        parts.push(source.to_string());
        current = source.source();
    }
    parts.join(" -> ")
}

pub fn login_sso(profile_name: &str) -> Result<LoginResult> {
    ensure_safe_profile_name(profile_name)?;

    let output = Command::new("aws")
        .arg("sso")
        .arg("login")
        .arg("--profile")
        .arg(profile_name)
        .output()
        .context("failed to execute aws sso login")?;

    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    let success = output.status.success();

    let message = if success {
        "SSO login succeeded".to_string()
    } else {
        format!("SSO login failed with status {}", output.status)
    };

    Ok(LoginResult {
        profile_name: profile_name.to_string(),
        success,
        message,
        stdout: if stdout.is_empty() {
            None
        } else {
            Some(stdout)
        },
        stderr: if stderr.is_empty() {
            None
        } else {
            Some(stderr)
        },
    })
}
