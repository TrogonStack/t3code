//! Labels for T3 Connect device requests and trusted devices in Sharing & access.

use crate::settings_access::{ClientMetadata, ConnectDevice, ConnectDeviceRequest};
use crate::usage::parse_timestamp;
use crate::usage_data::{Zone, format_date_time_medium};

/// `describeConnectDeviceClient`: the device's own claims, deduplicated. The verification code is
/// what the user should trust.
pub fn describe_client(client: Option<&ClientMetadata>) -> String {
    let mut bits: Vec<&str> = Vec::new();
    if let Some(client) = client {
        for value in [
            client.label.as_deref(),
            client.os.as_deref(),
            client.browser.as_deref(),
            client.ip_address.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            if !value.is_empty() && !bits.contains(&value) {
                bits.push(value);
            }
        }
    }
    if bits.is_empty() {
        "Unknown device".to_owned()
    } else {
        bits.join(" · ")
    }
}

/// `connectDeviceName`: the dialog title's name for a trusted device.
pub fn device_name(device: &ConnectDevice) -> String {
    device
        .client
        .as_ref()
        .and_then(|client| {
            client
                .label
                .clone()
                .or_else(|| client.os.clone())
                .or_else(|| client.browser.clone())
        })
        .unwrap_or_else(|| "this device".to_owned())
}

/// `formatAccessTimestamp` for the known-device row.
pub fn trusted_since(approved_at: &str) -> String {
    match parse_timestamp(approved_at) {
        Some(at) => format!(
            "Trusted since {}",
            format_date_time_medium(at, &Zone::detect())
        ),
        None => format!("Trusted since {approved_at}"),
    }
}

pub fn request_description(request: &ConnectDeviceRequest) -> String {
    format!(
        "{}. Approve only if the device in front of you shows this code.",
        describe_client(request.client.as_ref())
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn client(label: Option<&str>, os: Option<&str>) -> ClientMetadata {
        ClientMetadata {
            label: label.map(str::to_owned),
            device_type: "desktop".to_owned(),
            os: os.map(str::to_owned),
            browser: None,
            ip_address: None,
        }
    }

    #[test]
    fn descriptions_keep_claims_once_and_fall_back_to_unknown() {
        let metadata = ClientMetadata {
            label: Some("Mac".to_owned()),
            device_type: "desktop".to_owned(),
            os: Some("Mac".to_owned()),
            browser: Some("T3 Code".to_owned()),
            ip_address: Some("100.64.0.1".to_owned()),
        };
        assert_eq!(
            describe_client(Some(&metadata)),
            "Mac · T3 Code · 100.64.0.1"
        );
        assert_eq!(describe_client(None), "Unknown device");
        assert_eq!(
            describe_client(Some(&ClientMetadata::default())),
            "Unknown device"
        );
    }

    #[test]
    fn device_names_and_timestamps_follow_the_web_fallbacks() {
        let mut device = ConnectDevice {
            proof_key_thumbprint: "thumb".to_owned(),
            verification_code: "ABCD-1234".to_owned(),
            client: None,
            approved_at: "2026-01-01T00:00:00.000Z".to_owned(),
        };
        assert_eq!(device_name(&device), "this device");
        device.client = Some(client(None, Some("macOS")));
        assert_eq!(device_name(&device), "macOS");
        let at = parse_timestamp(&device.approved_at).unwrap();
        assert_eq!(
            trusted_since(&device.approved_at),
            format!(
                "Trusted since {}",
                format_date_time_medium(at, &Zone::detect())
            )
        );
        assert_eq!(trusted_since("nope"), "Trusted since nope");
    }
}
