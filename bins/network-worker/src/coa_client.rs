use std::net::SocketAddr;
use std::time::Duration;
use telcore_core::{
    decode_rfc5176_response, encode_rfc5176_packet, Rfc5176Request, Rfc5176Response,
};
use tokio::net::UdpSocket;

#[derive(Debug, thiserror::Error)]
pub enum UdpCoaError {
    #[error("RFC 5176 codec error: {0}")]
    Codec(#[from] telcore_core::CoaError),
    #[error("UDP I/O error: {0}")]
    Io(#[from] std::io::Error),
    #[error("NAS timed out after {0}ms")]
    Timeout(u64),
}

/// Sends an RFC 5176 RADIUS CoA-Request or Disconnect-Request over UDP and verifies the
/// cryptographic MD5 Response Authenticator returned by the BRAS / NAS.
pub async fn send_rfc5176_udp(
    target: SocketAddr,
    request: &Rfc5176Request,
    shared_secret: &[u8],
    timeout_ms: u64,
) -> Result<Rfc5176Response, UdpCoaError> {
    let (wire, req_auth) = encode_rfc5176_packet(request, shared_secret)?;
    let bind_addr = if target.is_ipv6() {
        "[::]:0"
    } else {
        "0.0.0.0:0"
    };
    let socket = UdpSocket::bind(bind_addr).await?;
    socket.connect(target).await?;
    socket.send(&wire).await?;

    let mut buf = [0u8; 4096];
    let recv_len = tokio::time::timeout(Duration::from_millis(timeout_ms), socket.recv(&mut buf))
        .await
        .map_err(|_| UdpCoaError::Timeout(timeout_ms))??;

    let response = decode_rfc5176_response(
        &buf[..recv_len],
        request.identifier,
        &req_auth,
        shared_secret,
    )?;
    Ok(response)
}
