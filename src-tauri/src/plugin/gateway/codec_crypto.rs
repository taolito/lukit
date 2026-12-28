use std::io::{Read, Write};

use base64::engine::general_purpose::{STANDARD, STANDARD_NO_PAD, URL_SAFE, URL_SAFE_NO_PAD};
use base64::Engine;
use flate2::read::{DeflateDecoder, GzDecoder, ZlibDecoder};
use flate2::write::{DeflateEncoder, GzEncoder, ZlibEncoder};
use flate2::Compression;
use ring::{digest, hmac};

use crate::error::{LukitError, LukitResult};

/// 单次编解码/哈希/压缩输入上限（8 MiB）
pub(super) const MAX_CODEC_INPUT_BYTES: usize = 8 * 1024 * 1024;
/// 单次解压输出上限（16 MiB，防 Zip Bomb 内存耗尽）
pub(super) const MAX_DECOMPRESSED_BYTES: usize = 16 * 1024 * 1024;

/// 将字符串按指定输入编码（utf8 / base64 / hex）解码为原始字节并执行体积限制
pub(super) fn decode_input_bytes(data: &str, encoding: &str) -> LukitResult<Vec<u8>> {
    let norm = encoding.trim().to_ascii_lowercase();
    let bytes = match norm.as_str() {
        "" | "utf8" | "utf-8" | "text" => data.as_bytes().to_vec(),
        "hex" => {
            let clean: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            hex::decode(&clean).map_err(|e| {
                LukitError::InvalidPluginAction(format!("无效的 hex 输入：{e}"))
            })?
        }
        "base64" | "base64url" | "base64-url" => {
            let clean: String = data.chars().filter(|c| !c.is_ascii_whitespace()).collect();
            STANDARD
                .decode(&clean)
                .or_else(|_| STANDARD_NO_PAD.decode(&clean))
                .or_else(|_| URL_SAFE.decode(&clean))
                .or_else(|_| URL_SAFE_NO_PAD.decode(&clean))
                .map_err(|e| {
                    LukitError::InvalidPluginAction(format!("无效的 base64 输入：{e}"))
                })?
        }
        other => {
            return Err(LukitError::InvalidPluginAction(format!(
                "不支持的输入编码 '{other}'，可选：utf8 / base64 / hex"
            )));
        }
    };

    if bytes.len() > MAX_CODEC_INPUT_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "输入数据超过上限（{} 字节，最大允许 {} 字节）",
            bytes.len(),
            MAX_CODEC_INPUT_BYTES
        )));
    }
    Ok(bytes)
}

/// 将原始字节按指定输出编码（hex / base64 / base64url / utf8）编码为字符串
pub(super) fn encode_output_bytes(bytes: &[u8], encoding: &str) -> LukitResult<(&'static str, String)> {
    let norm = encoding.trim().to_ascii_lowercase();
    match norm.as_str() {
        "hex" => Ok(("hex", hex::encode(bytes))),
        "base64" => Ok(("base64", STANDARD.encode(bytes))),
        "base64url" | "base64-url" => Ok(("base64url", URL_SAFE_NO_PAD.encode(bytes))),
        "utf8" | "utf-8" | "text" => {
            let text = String::from_utf8(bytes.to_vec()).map_err(|e| {
                LukitError::InvalidPluginAction(format!(
                    "输出字节不是有效的 UTF-8 文本，请改用 base64 或 hex 输出：{e}"
                ))
            })?;
            Ok(("utf8", text))
        }
        other => Err(LukitError::InvalidPluginAction(format!(
            "不支持的输出编码 '{other}'，可选：hex / base64 / base64url / utf8"
        ))),
    }
}

fn normalize_algo_key(algorithm: &str) -> String {
    algorithm
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|c| *c != '-' && *c != '_')
        .collect()
}

/// 跨平台通用哈希/校验和计算（不依赖浏览器 Secure Context / crypto.subtle）
pub(super) fn compute_hash(algorithm: &str, data: &[u8]) -> LukitResult<(&'static str, Vec<u8>)> {
    match normalize_algo_key(algorithm).as_str() {
        "md5" => Ok(("md5", md5_digest(data).to_vec())),
        "sha1" => Ok((
            "sha1",
            digest::digest(&digest::SHA1_FOR_LEGACY_USE_ONLY, data)
                .as_ref()
                .to_vec(),
        )),
        "sha256" => Ok(("sha256", digest::digest(&digest::SHA256, data).as_ref().to_vec())),
        "sha384" => Ok(("sha384", digest::digest(&digest::SHA384, data).as_ref().to_vec())),
        "sha512" => Ok(("sha512", digest::digest(&digest::SHA512, data).as_ref().to_vec())),
        "crc32" => Ok(("crc32", crc32_ieee(data).to_be_bytes().to_vec())),
        _ => Err(LukitError::InvalidPluginAction(format!(
            "不支持的哈希算法 '{algorithm}'，可选：md5 / sha1 / sha256 / sha384 / sha512 / crc32"
        ))),
    }
}

/// 跨平台通用 HMAC 计算（不依赖浏览器 Secure Context / crypto.subtle）
pub(super) fn compute_hmac(
    algorithm: &str,
    key: &[u8],
    data: &[u8],
) -> LukitResult<(&'static str, Vec<u8>)> {
    match normalize_algo_key(algorithm).as_str() {
        "md5" => Ok(("md5", hmac_md5(key, data).to_vec())),
        "sha1" => {
            let k = hmac::Key::new(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY, key);
            Ok(("sha1", hmac::sign(&k, data).as_ref().to_vec()))
        }
        "sha256" => {
            let k = hmac::Key::new(hmac::HMAC_SHA256, key);
            Ok(("sha256", hmac::sign(&k, data).as_ref().to_vec()))
        }
        "sha384" => {
            let k = hmac::Key::new(hmac::HMAC_SHA384, key);
            Ok(("sha384", hmac::sign(&k, data).as_ref().to_vec()))
        }
        "sha512" => {
            let k = hmac::Key::new(hmac::HMAC_SHA512, key);
            Ok(("sha512", hmac::sign(&k, data).as_ref().to_vec()))
        }
        _ => Err(LukitError::InvalidPluginAction(format!(
            "不支持的 HMAC 算法 '{algorithm}'，可选：md5 / sha1 / sha256 / sha384 / sha512"
        ))),
    }
}

/// 跨平台通用压缩原语（不依赖 WebView CompressionStream 支持情况）
pub(super) fn compress_bytes(
    algorithm: &str,
    data: &[u8],
    level: Option<u32>,
) -> LukitResult<(&'static str, Vec<u8>)> {
    let compression = Compression::new(level.unwrap_or(6).min(9));
    match normalize_algo_key(algorithm).as_str() {
        "gzip" | "gz" => {
            let mut enc = GzEncoder::new(Vec::new(), compression);
            enc.write_all(data)
                .map_err(|e| LukitError::InvalidPluginAction(format!("gzip 压缩失败：{e}")))?;
            let out = enc
                .finish()
                .map_err(|e| LukitError::InvalidPluginAction(format!("gzip 压缩完成失败：{e}")))?;
            Ok(("gzip", out))
        }
        "deflate" | "zlib" => {
            let mut enc = ZlibEncoder::new(Vec::new(), compression);
            enc.write_all(data)
                .map_err(|e| LukitError::InvalidPluginAction(format!("deflate 压缩失败：{e}")))?;
            let out = enc
                .finish()
                .map_err(|e| LukitError::InvalidPluginAction(format!("deflate 压缩完成失败：{e}")))?;
            Ok(("deflate", out))
        }
        "deflateraw" | "raw" => {
            let mut enc = DeflateEncoder::new(Vec::new(), compression);
            enc.write_all(data).map_err(|e| {
                LukitError::InvalidPluginAction(format!("deflate-raw 压缩失败：{e}"))
            })?;
            let out = enc.finish().map_err(|e| {
                LukitError::InvalidPluginAction(format!("deflate-raw 压缩完成失败：{e}"))
            })?;
            Ok(("deflate-raw", out))
        }
        _ => Err(LukitError::InvalidPluginAction(format!(
            "不支持的压缩算法 '{algorithm}'，可选：gzip / deflate / deflate-raw"
        ))),
    }
}

fn read_bounded<R: Read>(reader: R, algo: &str) -> LukitResult<Vec<u8>> {
    let mut out = Vec::new();
    let mut limited = reader.take((MAX_DECOMPRESSED_BYTES + 1) as u64);
    limited
        .read_to_end(&mut out)
        .map_err(|e| LukitError::InvalidPluginAction(format!("{algo} 解压失败：{e}")))?;
    if out.len() > MAX_DECOMPRESSED_BYTES {
        return Err(LukitError::InvalidPluginAction(format!(
            "{algo} 解压结果超过安全上限（{} 字节）",
            MAX_DECOMPRESSED_BYTES
        )));
    }
    Ok(out)
}

/// 跨平台通用解压原语（带 Zip Bomb 体积保护）
pub(super) fn decompress_bytes(algorithm: &str, data: &[u8]) -> LukitResult<(&'static str, Vec<u8>)> {
    match normalize_algo_key(algorithm).as_str() {
        "gzip" | "gz" => Ok(("gzip", read_bounded(GzDecoder::new(data), "gzip")?)),
        "deflate" | "zlib" => Ok(("deflate", read_bounded(ZlibDecoder::new(data), "deflate")?)),
        "deflateraw" | "raw" => Ok((
            "deflate-raw",
            read_bounded(DeflateDecoder::new(data), "deflate-raw")?,
        )),
        _ => Err(LukitError::InvalidPluginAction(format!(
            "不支持的解压算法 '{algorithm}'，可选：gzip / deflate / deflate-raw"
        ))),
    }
}

/// 标准 IEEE 802.3 CRC-32（与 zlib.crc32 / PNG / ZIP 一致）
fn crc32_ieee(data: &[u8]) -> u32 {
    let mut crc: u32 = 0xFFFF_FFFF;
    for &b in data {
        crc ^= b as u32;
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
        }
    }
    !crc
}

/// 纯 Rust RFC 1321 MD5（零额外依赖）
fn md5_digest(input: &[u8]) -> [u8; 16] {
    const S: [u32; 64] = [
        7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22, 7, 12, 17, 22,
        5,  9, 14, 20, 5,  9, 14, 20, 5,  9, 14, 20, 5,  9, 14, 20,
        4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23, 4, 11, 16, 23,
        6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21, 6, 10, 15, 21,
    ];
    const K: [u32; 64] = [
        0xd76aa478, 0xe8c7b756, 0x242070db, 0xc1bdceee, 0xf57c0faf, 0x4787c62a, 0xa8304613, 0xfd469501,
        0x698098d8, 0x8b44f7af, 0xffff5bb1, 0x895cd7be, 0x6b901122, 0xfd987193, 0xa679438e, 0x49b40821,
        0xf61e2562, 0xc040b340, 0x265e5a51, 0xe9b6c7aa, 0xd62f105d, 0x02441453, 0xd8a1e681, 0xe7d3fbc8,
        0x21e1cde6, 0xc33707d6, 0xf4d50d87, 0x455a14ed, 0xa9e3e905, 0xfcefa3f8, 0x676f02d9, 0x8d2a4c8a,
        0xfffa3942, 0x8771f681, 0x6d9d6122, 0xfde5380c, 0xa4beea44, 0x4bdecfa9, 0xf6bb4b60, 0xbebfbc70,
        0x289b7ec6, 0xeaa127fa, 0xd4ef3085, 0x04881d05, 0xd9d4d039, 0xe6db99e5, 0x1fa27cf8, 0xc4ac5665,
        0xf4292244, 0x432aff97, 0xab9423a7, 0xfc93a039, 0x655b59c3, 0x8f0ccc92, 0xffeff47d, 0x85845dd1,
        0x6fa87e4f, 0xfe2ce6e0, 0xa3014314, 0x4e0811a1, 0xf7537e82, 0xbd3af235, 0x2ad7d2bb, 0xeb86d391,
    ];

    let bit_len = (input.len() as u64).wrapping_mul(8);
    let mut msg = Vec::with_capacity(((input.len() + 9 + 63) / 64) * 64);
    msg.extend_from_slice(input);
    msg.push(0x80);
    while msg.len() % 64 != 56 {
        msg.push(0);
    }
    msg.extend_from_slice(&bit_len.to_le_bytes());

    let mut a0: u32 = 0x6745_2301;
    let mut b0: u32 = 0xefcd_ab89;
    let mut c0: u32 = 0x98ba_dcfe;
    let mut d0: u32 = 0x1032_5476;

    for chunk in msg.chunks_exact(64) {
        let mut m = [0u32; 16];
        for (i, word) in chunk.chunks_exact(4).enumerate() {
            m[i] = u32::from_le_bytes([word[0], word[1], word[2], word[3]]);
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
            let sum = a.wrapping_add(f).wrapping_add(K[i]).wrapping_add(m[g]);
            b = b.wrapping_add(sum.rotate_left(S[i]));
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

/// RFC 2104 HMAC-MD5
fn hmac_md5(key: &[u8], data: &[u8]) -> [u8; 16] {
    let mut block_key = [0u8; 64];
    if key.len() > 64 {
        let hashed = md5_digest(key);
        block_key[..16].copy_from_slice(&hashed);
    } else {
        block_key[..key.len()].copy_from_slice(key);
    }
    let mut ipad = Vec::with_capacity(64 + data.len());
    let mut opad = Vec::with_capacity(64 + 16);
    for &b in &block_key {
        ipad.push(b ^ 0x36);
        opad.push(b ^ 0x5c);
    }
    ipad.extend_from_slice(data);
    let inner = md5_digest(&ipad);
    opad.extend_from_slice(&inner);
    md5_digest(&opad)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_hash_vectors() {
        let (alg, bytes) = compute_hash("MD5", b"abc").unwrap();
        assert_eq!(alg, "md5");
        assert_eq!(hex::encode(&bytes), "900150983cd24fb0d6963f7d28e17f72");

        let (alg, bytes) = compute_hash("SHA-1", b"abc").unwrap();
        assert_eq!(alg, "sha1");
        assert_eq!(hex::encode(&bytes), "a9993e364706816aba3e25717850c26c9cd0d89d");

        let (alg, bytes) = compute_hash("SHA-256", b"abc").unwrap();
        assert_eq!(alg, "sha256");
        assert_eq!(
            hex::encode(&bytes),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        let (alg, bytes) = compute_hash("crc32", b"123456789").unwrap();
        assert_eq!(alg, "crc32");
        assert_eq!(hex::encode(&bytes), "cbf43926");
    }

    #[test]
    fn test_hmac_vectors() {
        // RFC 2104 / 2202 HMAC-MD5
        let (alg, bytes) = compute_hmac("md5", b"Jefe", b"what do ya want for nothing?").unwrap();
        assert_eq!(alg, "md5");
        assert_eq!(hex::encode(&bytes), "750c783e6ab0b503eaa86e310a5db738");

        // RFC 4231 HMAC-SHA256
        let (alg, bytes) =
            compute_hmac("SHA-256", b"Jefe", b"what do ya want for nothing?").unwrap();
        assert_eq!(alg, "sha256");
        assert_eq!(
            hex::encode(&bytes),
            "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843"
        );

        let (enc, b64url) = encode_output_bytes(&bytes, "base64url").unwrap();
        assert_eq!(enc, "base64url");
        assert!(!b64url.contains('='));
    }

    #[test]
    fn test_compress_decompress_roundtrip() {
        let sample = "Lukit 跨平台编解码与压缩原语测试 — ".repeat(64);
        for algo in ["gzip", "deflate", "deflate-raw"] {
            let (norm, compressed) = compress_bytes(algo, sample.as_bytes(), Some(6)).unwrap();
            assert_eq!(norm, algo);
            assert!(compressed.len() < sample.len());

            let (d_norm, restored) = decompress_bytes(algo, &compressed).unwrap();
            assert_eq!(d_norm, algo);
            assert_eq!(restored, sample.as_bytes());
        }
    }

    #[test]
    fn test_decode_input_encodings() {
        assert_eq!(decode_input_bytes("hello", "utf8").unwrap(), b"hello");
        assert_eq!(decode_input_bytes("68656c6c6f", "hex").unwrap(), b"hello");
        assert_eq!(decode_input_bytes("aGVsbG8=", "base64").unwrap(), b"hello");
        assert_eq!(decode_input_bytes("aGVsbG8", "base64").unwrap(), b"hello");
    }
}
