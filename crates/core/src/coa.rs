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

pub fn select_packet_code(strategy: NasStrategy, event: ProvisioningEventType) -> RadiusPacketCode {
    if event == ProvisioningEventType::ServiceTerminated {
        return RadiusPacketCode::DisconnectRequest;
    }
    match strategy {
        NasStrategy::Coa => RadiusPacketCode::CoaRequest,
        NasStrategy::Disconnect => RadiusPacketCode::DisconnectRequest,
    }
}

pub fn compute_retry_delay_secs(attempts: u32, base_secs: u64, max_secs: u64) -> u64 {
    let shift = attempts.saturating_sub(1).min(16);
    base_secs
        .saturating_mul(1u64 << shift)
        .min(max_secs.max(base_secs))
}

/// Pure-Rust RFC 1321 MD5 implementation used exclusively for RFC 5176 RADIUS Request/Response
/// Authenticator calculation (required by the RADIUS wire protocol).
pub(crate) fn md5_digest(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 5, 9, 14, 20, 5, 9, 14, 20, 5,
        9, 14, 20, 5, 9, 14, 20, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 6, 10,
        15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613,
        0xfd469501, 0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193,
        0xa679438e, 0x49b40821, 0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d,
        0x02441453, 0xd8a1e681, 0xe7d3fbc8, 0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed,
        0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a, 0xfffa3942, 0x8771f681, 0x6d9d6122,
        0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70, 0x289b7ec6, 0xeaa127fa,
        0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665, 0xf4292244,
        0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb,
        0xeb86d391,
    ];

    let mut msg = input.to_vec();
    let bit_len = (input.len() as u64).wrapping_mul(8);
    msg.push(0x80);
    while (msg.len() % 64) != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x67452301;
    let mut b0: u32 = 0xefcdab89;
    let mut c0: u32 = 0x98badcfe;
    let mut d0: u32 = 0x10325476;

    for chunk in msg.as_chunks::<64>().0 {
        let mut m = [0u32; 16];
        for (i, word) in m.iter_mut().enumerate() {
            let off = i * 4;
            *word =
                u32::from_le_bytes([chunk[off], chunk[off + 1], chunk[off + 2], chunk[off + 3]]);
        }
        let (mut a, mut b, mut c, mut d) = (a0, b0, c0, d0);
        for i in 0..64 {
            let (f, g) = match i {
                0..=15 => ((b & c) | ((!b) & d), i),
                16..=31 => ((d & b) | ((!d) & c), (5 * i + 1) % 16),
                32..=47 => (b ^ c ^ d, (3 * i + 5) % 16),
                _ => (c ^ (b | (!d)), (7 * i) % 16),
            };
            let tmp = d;
            d = c;
            c = b;
            b = b.wrapping_add(
                a.wrapping_add(f)
                    .wrapping_add(K[i])
                    .wrapping_add(m[g])
                    .rotate_left(S[i]),
            );
            a = tmp;
        }
        a0 = a0.wrapping_add(a);
        b0 = b0.wrapping_add(b);
        c0 = c0.wrapping_add(c);
        d0 = d0.wrapping_add(d);
    }

    let mut out = [0u8; 16];
    out[0..4].copy_from_slice(&a0.to_le_bytes());
    out[4..8].copy_from_slice(&b0.to_le_bytes());
    out[8..12].copy_from_slice(&c0.to_le_bytes());
    out[12..16].copy_from_slice(&d0.to_le_bytes());
    out
}

fn push_attr(buf: &mut Vec<u8>, attr_type: u8, value: &[u8]) -> Result<(), CoaError> {
    if value.len() > 253 {
        return Err(CoaError::AttributeTooLong(format!("type {attr_type}")));
    }
    buf.push(attr_type);
    buf.push((value.len() + 2) as u8);
    buf.extend_from_slice(value);
    Ok(())
}

fn push_mikrotik_rate_limit(buf: &mut Vec<u8>, rate_limit: &str) -> Result<(), CoaError> {
    let bytes = rate_limit.as_bytes();
    if bytes.len() > 245 {
        return Err(CoaError::AttributeTooLong("Mikrotik-Rate-Limit".into()));
    }
    let mut vsa = Vec::with_capacity(6 + bytes.len());
    // MikroTik Vendor ID = 14988, Vendor Type 8 = Mikrotik-Rate-Limit
    vsa.extend_from_slice(&14988u32.to_be_bytes());
    vsa.push(8);
    vsa.push((bytes.len() + 2) as u8);
    vsa.extend_from_slice(bytes);
    push_attr(buf, 26, &vsa)
}

pub fn encode_rfc5176_packet(
    req: &Rfc5176Request,
    shared_secret: &[u8],
) -> Result<(Vec<u8>, [u8; 16]), CoaError> {
    if shared_secret.is_empty() {
        return Err(CoaError::EmptySecret);
    }

    let mut attrs = Vec::new();
    push_attr(&mut attrs, 1, req.username.as_bytes())?;
    if let Some(ref sid) = req.acct_session_id {
        if !sid.is_empty() {
            push_attr(&mut attrs, 44, sid.as_bytes())?;
        }
    }
    if let Some(ip) = req.framed_ip {
        push_attr(&mut attrs, 8, &ip.octets())?;
    }
    if let Some(ref filter) = req.filter_id {
        if !filter.is_empty() {
            push_attr(&mut attrs, 11, filter.as_bytes())?;
        }
    }
    if let Some(ref rate) = req.mikrotik_rate_limit {
        if !rate.is_empty() {
            push_mikrotik_rate_limit(&mut attrs, rate)?;
        }
    }

    let total_len = 20 + attrs.len();
    if total_len > 4096 {
        return Err(CoaError::InvalidPacket("packet exceeds 4096 bytes".into()));
    }

    let mut pkt = Vec::with_capacity(total_len);
    pkt.push(req.code as u8);
    pkt.push(req.identifier);
    pkt.extend_from_slice(&(total_len as u16).to_be_bytes());
    pkt.extend_from_slice(&[0u8; 16]);
    pkt.extend_from_slice(&attrs);

    // RFC 5176 Section 3: Request Authenticator = MD5(Code + ID + Length + 16 zero octets + Attributes + Secret)
    let mut hash_input = Vec::with_capacity(pkt.len() + shared_secret.len());
    hash_input.extend_from_slice(&pkt);
    hash_input.extend_from_slice(shared_secret);
    let authenticator = md5_digest(&hash_input);
    pkt[4..20].copy_from_slice(&authenticator);

    Ok((pkt, authenticator))
}

pub fn encode_rfc5176_response(
    code: RadiusPacketCode,
    identifier: u8,
    request_authenticator: &[u8; 16],
    reply_message: Option<&str>,
    error_cause: Option<u32>,
    shared_secret: &[u8],
) -> Result<Vec<u8>, CoaError> {
    if shared_secret.is_empty() {
        return Err(CoaError::EmptySecret);
    }

    let mut attrs = Vec::new();
    if let Some(msg) = reply_message {
        push_attr(&mut attrs, 18, msg.as_bytes())?;
    }
    if let Some(cause) = error_cause {
        push_attr(&mut attrs, 101, &cause.to_be_bytes())?;
    }

    let total_len = 20 + attrs.len();
    let mut pkt = Vec::with_capacity(total_len);
    pkt.push(code as u8);
    pkt.push(identifier);
    pkt.extend_from_slice(&(total_len as u16).to_be_bytes());
    pkt.extend_from_slice(request_authenticator);
    pkt.extend_from_slice(&attrs);

    let mut hash_input = Vec::with_capacity(pkt.len() + shared_secret.len());
    hash_input.extend_from_slice(&pkt);
    hash_input.extend_from_slice(shared_secret);
    let resp_auth = md5_digest(&hash_input);
    pkt[4..20].copy_from_slice(&resp_auth);

    Ok(pkt)
}

pub fn decode_rfc5176_response(
    bytes: &[u8],
    expected_identifier: u8,
    request_authenticator: &[u8; 16],
    shared_secret: &[u8],
) -> Result<Rfc5176Response, CoaError> {
    if shared_secret.is_empty() {
        return Err(CoaError::EmptySecret);
    }
    if bytes.len() < 20 {
        return Err(CoaError::InvalidPacket(
            "packet shorter than 20 bytes".into(),
        ));
    }

    let code = RadiusPacketCode::from_u8(bytes[0])?;
    let identifier = bytes[1];
    if identifier != expected_identifier {
        return Err(CoaError::IdentifierMismatch {
            expected: expected_identifier,
            actual: identifier,
        });
    }

    let length = u16::from_be_bytes([bytes[2], bytes[3]]) as usize;
    if length < 20 || length > bytes.len() {
        return Err(CoaError::InvalidPacket(format!(
            "invalid declared length {length} for {} bytes",
            bytes.len()
        )));
    }

    let received_auth = &bytes[4..20];
    let attrs = &bytes[20..length];

    let mut hash_input = Vec::with_capacity(length + shared_secret.len());
    hash_input.extend_from_slice(&bytes[0..4]);
    hash_input.extend_from_slice(request_authenticator);
    hash_input.extend_from_slice(attrs);
    hash_input.extend_from_slice(shared_secret);
    let expected_auth = md5_digest(&hash_input);
    if received_auth != expected_auth {
        return Err(CoaError::InvalidAuthenticator);
    }

    let mut reply_message = None;
    let mut error_cause = None;
    let mut cursor = 0usize;
    while cursor + 2 <= attrs.len() {
        let attr_type = attrs[cursor];
        let attr_len = attrs[cursor + 1] as usize;
        if attr_len < 2 || cursor + attr_len > attrs.len() {
            return Err(CoaError::InvalidPacket("malformed AVP length".into()));
        }
        let val = &attrs[cursor + 2..cursor + attr_len];
        match attr_type {
            18 => {
                reply_message = Some(String::from_utf8_lossy(val).to_string());
            }
            101 if val.len() == 4 => {
                error_cause = Some(u32::from_be_bytes([val[0], val[1], val[2], val[3]]));
            }
            _ => {}
        }
        cursor += attr_len;
    }

    Ok(Rfc5176Response {
        code,
        identifier,
        reply_message,
        error_cause,
    })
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
