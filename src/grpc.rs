use http::HeaderMap;

/// Maximum raw payload size for a single declarative gRPC request frame (1 MiB).
pub const MAX_GRPC_PAYLOAD_BYTES: usize = 1024 * 1024;

/// Decode standard RFC 4648 Base64 (ignoring ASCII whitespace, supporting `=` padding).
pub fn decode_base64(input: &str) -> Result<Vec<u8>, String> {
    let cleaned: Vec<u8> = input.bytes().filter(|b| !b.is_ascii_whitespace()).collect();
    if cleaned.is_empty() {
        return Ok(Vec::new());
    }
    if cleaned.len() % 4 != 0 {
        return Err("invalid base64 length (must be a multiple of 4)".into());
    }
    let mut out = Vec::with_capacity((cleaned.len() / 4) * 3);
    for (chunk_idx, chunk) in cleaned.chunks_exact(4).enumerate() {
        let is_last = (chunk_idx + 1) * 4 == cleaned.len();
        let decode_char = |b: u8| -> Result<Option<u8>, String> {
            match b {
                b'A'..=b'Z' => Ok(Some(b - b'A')),
                b'a'..=b'z' => Ok(Some(b - b'a' + 26)),
                b'0'..=b'9' => Ok(Some(b - b'0' + 52)),
                b'+' => Ok(Some(62)),
                b'/' => Ok(Some(63)),
                b'=' => Ok(None),
                _ => Err(format!("invalid base64 character '{}'", b as char)),
            }
        };
        let a = decode_char(chunk[0])?
            .ok_or_else(|| "unexpected base64 padding in position 0".to_string())?;
        let b = decode_char(chunk[1])?
            .ok_or_else(|| "unexpected base64 padding in position 1".to_string())?;
        let c = decode_char(chunk[2])?;
        let d = decode_char(chunk[3])?;
        if (c.is_none() || d.is_none()) && !is_last {
            return Err("unexpected base64 padding before final quantum".into());
        }
        if c.is_none() && d.is_some() {
            return Err("invalid base64 padding sequence".into());
        }
        out.push((a << 2) | (b >> 4));
        if let Some(cv) = c {
            out.push((b << 4) | (cv >> 2));
            if let Some(dv) = d {
                out.push((cv << 6) | dv);
            }
        }
        if out.len() > MAX_GRPC_PAYLOAD_BYTES {
            return Err(format!(
                "decoded gRPC payload exceeds limit ({MAX_GRPC_PAYLOAD_BYTES} bytes)"
            ));
        }
    }
    Ok(out)
}

/// Encode bytes using standard RFC 4648 Base64.
pub fn encode_base64(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = if chunk.len() > 1 { chunk[1] } else { 0 };
        let b2 = if chunk.len() > 2 { chunk[2] } else { 0 };
        out.push(TABLE[(b0 >> 2) as usize] as char);
        out.push(TABLE[(((b0 & 0x03) << 4) | (b1 >> 4)) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[(((b1 & 0x0f) << 2) | (b2 >> 6)) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(b2 & 0x3f) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

/// Wrap raw protobuf/JSON message bytes in a standard uncompressed 5-byte gRPC
/// Length-Prefixed-Message frame: `[0x00, len_be_u32, payload...]`.
pub fn encode_grpc_frame(payload: &[u8]) -> Result<Vec<u8>, String> {
    if payload.len() > MAX_GRPC_PAYLOAD_BYTES {
        return Err(format!(
            "gRPC payload exceeds limit ({MAX_GRPC_PAYLOAD_BYTES} bytes)"
        ));
    }
    let len = payload.len() as u32;
    let mut framed = Vec::with_capacity(5 + payload.len());
    framed.push(0u8);
    framed.extend_from_slice(&len.to_be_bytes());
    framed.extend_from_slice(payload);
    Ok(framed)
}

/// Unwrap the first uncompressed 5-byte gRPC Length-Prefixed-Message frame.
/// Empty response bodies (e.g. Trailers-Only gRPC error responses) yield `Ok(Vec::new())`.
pub fn decode_grpc_frame(framed: &[u8]) -> Result<Vec<u8>, String> {
    if framed.is_empty() {
        return Ok(Vec::new());
    }
    if framed.len() < 5 {
        return Err("truncated gRPC frame header (< 5 bytes)".into());
    }
    let compressed = framed[0];
    if compressed != 0 {
        return Err(format!(
            "compressed gRPC response frame (flag={compressed}) is not supported"
        ));
    }
    let msg_len = u32::from_be_bytes([framed[1], framed[2], framed[3], framed[4]]) as usize;
    if framed.len() < 5 + msg_len {
        return Err(format!(
            "truncated gRPC frame body (declared {msg_len} bytes, got {})",
            framed.len() - 5
        ));
    }
    Ok(framed[5..5 + msg_len].to_vec())
}

/// Validate canonical gRPC HTTP/2 `:path` format: `/<Service>/<Method>`.
pub fn validate_grpc_path(path: &str) -> bool {
    let Some(rest) = path.strip_prefix('/') else {
        return false;
    };
    let mut parts = rest.split('/');
    let Some(service) = parts.next() else {
        return false;
    };
    let Some(method) = parts.next() else {
        return false;
    };
    if parts.next().is_some() {
        return false;
    }
    let valid_seg = |s: &str| {
        !s.is_empty()
            && s.bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
    };
    valid_seg(service) && valid_seg(method)
}

/// Extract canonical `grpc-status` code (0..=16), preferring HTTP/2 TRAILERS
/// over response HEADERS (supporting both standard and Trailers-Only gRPC replies).
pub fn extract_grpc_status(headers: &HeaderMap, trailers: Option<&HeaderMap>) -> Option<i32> {
    let from_map = |m: &HeaderMap| -> Option<i32> {
        m.get("grpc-status")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<i32>().ok())
    };
    trailers.and_then(from_map).or_else(|| from_map(headers))
}

/// Extract optional `grpc-message` from HTTP/2 TRAILERS or HEADERS.
pub fn extract_grpc_message(headers: &HeaderMap, trailers: Option<&HeaderMap>) -> Option<String> {
    let from_map = |m: &HeaderMap| -> Option<String> {
        m.get("grpc-message")
            .and_then(|v| v.to_str().ok())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
    };
    trailers.and_then(from_map).or_else(|| from_map(headers))
}

#[cfg(test)]
mod tests {
    use super::*;
    use http::HeaderValue;

    #[test]
    fn base64_roundtrip_and_rejection() {
        for raw in [
            b"".as_slice(),
            b"a",
            b"ab",
            b"abc",
            b"\x08\x96\x01\x12\x05hello",
        ] {
            let enc = encode_base64(raw);
            let dec = decode_base64(&enc).expect("valid base64");
            assert_eq!(dec, raw);
        }
        assert!(decode_base64("not-valid!").is_err());
        assert!(decode_base64("abc").is_err());
    }

    #[test]
    fn grpc_framing_roundtrip_and_error_cases() {
        let payload = b"{\"order_id\":42}";
        let framed = encode_grpc_frame(payload).expect("encode frame");
        assert_eq!(framed[0], 0);
        assert_eq!(
            u32::from_be_bytes([framed[1], framed[2], framed[3], framed[4]]) as usize,
            payload.len()
        );
        assert_eq!(decode_grpc_frame(&framed).unwrap(), payload);
        assert_eq!(decode_grpc_frame(&[]).unwrap(), Vec::<u8>::new());
        assert!(decode_grpc_frame(&[0, 0, 0]).is_err());
        assert!(decode_grpc_frame(&[1, 0, 0, 0, 1, b'a']).is_err());
        assert!(decode_grpc_frame(&[0, 0, 0, 0, 10, b'a']).is_err());
    }

    #[test]
    fn grpc_path_and_trailers_status_extraction() {
        assert!(validate_grpc_path("/orders.v1.OrderService/GetOrder"));
        assert!(validate_grpc_path("/Health/Check"));
        assert!(!validate_grpc_path("/onlyone"));
        assert!(!validate_grpc_path("/a/b/c"));
        assert!(!validate_grpc_path("orders.v1.OrderService/GetOrder"));

        let mut hdrs = HeaderMap::new();
        hdrs.insert("grpc-status", HeaderValue::from_static("14"));
        let mut trls = HeaderMap::new();
        trls.insert("grpc-status", HeaderValue::from_static("0"));
        trls.insert("grpc-message", HeaderValue::from_static("ok"));
        assert_eq!(extract_grpc_status(&hdrs, Some(&trls)), Some(0));
        assert_eq!(extract_grpc_status(&hdrs, None), Some(14));
        assert_eq!(
            extract_grpc_message(&hdrs, Some(&trls)).as_deref(),
            Some("ok")
        );
    }
}
