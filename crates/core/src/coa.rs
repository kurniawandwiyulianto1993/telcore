use serde::{Deserialize, Serialize};
use std::net::Ipv4Addr;
use thiserror::Error;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CoaError {
    #[error("invalid RADIUS packet: {0}")]
    InvalidPacket(String),
    #[error("invalid response authenticator")]
    InvalidAuthenticator,
    #[error("identifier mismatch: expected {expected}, got {actual}")]
    IdentifierMismatch { expected: u8, actual: u8 },
    #[error("shared secret must not be empty")]
    EmptySecret,
    #[error("attribute value too long: {0}")]
    AttributeTooLong(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum ProvisioningEventType {
    #[serde(rename = "service.activated")]
    ServiceActivated,
    #[serde(rename = "service.suspended")]
    ServiceSuspended,
    #[serde(rename = "service.resumed")]
    ServiceResumed,
    #[serde(rename = "service.plan_changed")]
    ServicePlanChanged,
    #[serde(rename = "service.terminated")]
    ServiceTerminated,
}

impl ProvisioningEventType {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::ServiceActivated => "service.activated",
            Self::ServiceSuspended => "service.suspended",
            Self::ServiceResumed => "service.resumed",
            Self::ServicePlanChanged => "service.plan_changed",
            Self::ServiceTerminated => "service.terminated",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NasStrategy {
    Coa,
    Disconnect,
}

impl NasStrategy {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::Coa => "coa",
            Self::Disconnect => "disconnect",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NasVendorProfile {
    AccelPpp,
    Mikrotik,
    Standard,
}

impl NasVendorProfile {
    pub fn as_str(&self) -> &'static str {
        match self {
            Self::AccelPpp => "accel_ppp",
            Self::Mikrotik => "mikrotik",
            Self::Standard => "standard",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[repr(u8)]
pub enum RadiusPacketCode {
    DisconnectRequest = 40,
    DisconnectAck = 41,
    DisconnectNak = 42,
    CoaRequest = 43,
    CoaAck = 44,
    CoaNak = 45,
}

impl RadiusPacketCode {
    pub fn from_u8(code: u8) -> Result<Self, CoaError> {
        match code {
            40 => Ok(Self::DisconnectRequest),
            41 => Ok(Self::DisconnectAck),
            42 => Ok(Self::DisconnectNak),
            43 => Ok(Self::CoaRequest),
            44 => Ok(Self::CoaAck),
            45 => Ok(Self::CoaNak),
            other => Err(CoaError::InvalidPacket(format!(
                "unsupported RFC 5176 code {other}"
            ))),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            Self::DisconnectRequest => "Disconnect-Request",
            Self::DisconnectAck => "Disconnect-ACK",
            Self::DisconnectNak => "Disconnect-NAK",
            Self::CoaRequest => "CoA-Request",
            Self::CoaAck => "CoA-ACK",
            Self::CoaNak => "CoA-NAK",
        }
    }

    pub fn is_ack(&self) -> bool {
        matches!(self, Self::DisconnectAck | Self::CoaAck)
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rfc5176Request {
    pub code: RadiusPacketCode,
    pub identifier: u8,
    pub username: String,
    pub acct_session_id: Option<String>,
    pub framed_ip: Option<Ipv4Addr>,
    pub filter_id: Option<String>,
    pub mikrotik_rate_limit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Rfc5176Response {
    pub code: RadiusPacketCode,
    pub identifier: u8,
    pub reply_message: Option<String>,
    pub error_cause: Option<u32>,
}

pub fn select_packet_code(
    _strategy: NasStrategy,
    _event: ProvisioningEventType,
) -> RadiusPacketCode {
    RadiusPacketCode::DisconnectRequest
}

pub fn compute_retry_delay_secs(_attempts: u32, _base_secs: u64, _max_secs: u64) -> u64 {
    0
}

pub fn encode_rfc5176_packet(
    _req: &Rfc5176Request,
    _shared_secret: &[u8],
) -> Result<(Vec<u8>, [u8; 16]), CoaError> {
    Err(CoaError::InvalidPacket("not implemented".to_string()))
}

pub fn encode_rfc5176_response(
    _code: RadiusPacketCode,
    _identifier: u8,
    _request_authenticator: &[u8; 16],
    _reply_message: Option<&str>,
    _error_cause: Option<u32>,
    _shared_secret: &[u8],
) -> Result<Vec<u8>, CoaError> {
    Err(CoaError::InvalidPacket("not implemented".to_string()))
}

pub fn decode_rfc5176_response(
    _bytes: &[u8],
    _expected_identifier: u8,
    _request_authenticator: &[u8; 16],
    _shared_secret: &[u8],
) -> Result<Rfc5176Response, CoaError> {
    Err(CoaError::InvalidPacket("not implemented".to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_coa_vs_disconnect_strategy_and_computes_capped_backoff() {
        assert_eq!(
            select_packet_code(NasStrategy::Coa, ProvisioningEventType::ServicePlanChanged),
            RadiusPacketCode::CoaRequest
        );
        assert_eq!(
            select_packet_code(NasStrategy::Coa, ProvisioningEventType::ServiceTerminated),
            RadiusPacketCode::DisconnectRequest
        );
        assert_eq!(
            select_packet_code(
                NasStrategy::Disconnect,
                ProvisioningEventType::ServiceSuspended
            ),
            RadiusPacketCode::DisconnectRequest
        );

        assert_eq!(compute_retry_delay_secs(1, 5, 60), 5);
        assert_eq!(compute_retry_delay_secs(2, 5, 60), 10);
        assert_eq!(compute_retry_delay_secs(3, 5, 60), 20);
        assert_eq!(compute_retry_delay_secs(6, 5, 60), 60);
    }

    #[test]
    fn encodes_and_decodes_rfc5176_coa_and_disconnect_packets_with_md5_authenticator() {
        let secret = b"testing123-coa-secret";
        let req = Rfc5176Request {
            code: RadiusPacketCode::CoaRequest,
            identifier: 42,
            username: "budi@telcore.id".into(),
            acct_session_id: Some("sess-999".into()),
            framed_ip: Some(Ipv4Addr::new(103, 10, 20, 55)),
            filter_id: Some("prof-100m".into()),
            mikrotik_rate_limit: Some("50M/100M".into()),
        };

        let (wire, req_auth) = encode_rfc5176_packet(&req, secret).expect("encode request");
        assert_eq!(wire[0], 43);
        assert_eq!(wire[1], 42);
        let wire_len = u16::from_be_bytes([wire[2], wire[3]]) as usize;
        assert_eq!(wire_len, wire.len());

        let resp_wire = encode_rfc5176_response(
            RadiusPacketCode::CoaAck,
            42,
            &req_auth,
            Some("Rate limit updated"),
            None,
            secret,
        )
        .expect("encode response");

        let parsed =
            decode_rfc5176_response(&resp_wire, 42, &req_auth, secret).expect("decode response");
        assert_eq!(parsed.code, RadiusPacketCode::CoaAck);
        assert!(parsed.code.is_ack());
        assert_eq!(parsed.reply_message.as_deref(), Some("Rate limit updated"));

        // Tampered secret must fail authenticator check
        assert_eq!(
            decode_rfc5176_response(&resp_wire, 42, &req_auth, b"wrong-secret"),
            Err(CoaError::InvalidAuthenticator)
        );
    }
}
