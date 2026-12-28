/** 通用二进制/文本输入编码 */
export type CodecInputEncoding = "utf8" | "base64" | "hex";

/** 通用二进制/文本输出编码 */
export type CodecOutputEncoding = "hex" | "base64" | "base64url" | "utf8";

/** 宿主跨平台哈希/校验和算法（不依赖浏览器 Secure Context / crypto.subtle） */
export type CryptoHashAlgorithm = "md5" | "sha1" | "sha256" | "sha384" | "sha512" | "crc32";

/** 宿主跨平台 HMAC 算法 */
export type CryptoHmacAlgorithm = "md5" | "sha1" | "sha256" | "sha384" | "sha512";

/** 宿主跨平台压缩/解压算法（对齐 Web CompressionStream 命名） */
export type CodecCompressionAlgorithm = "gzip" | "deflate" | "deflate-raw";

export interface CryptoHashOptions {
  algorithm: CryptoHashAlgorithm | string;
  data: string;
  /** 默认 "utf8" */
  inputEncoding?: CodecInputEncoding;
  /** 默认 "hex" */
  outputEncoding?: Exclude<CodecOutputEncoding, "utf8">;
}

export interface CryptoHashResult {
  digest: string;
  algorithm: CryptoHashAlgorithm;
  outputEncoding: Exclude<CodecOutputEncoding, "utf8">;
  byteLength: number;
}

export interface CryptoHmacOptions {
  algorithm: CryptoHmacAlgorithm | string;
  data: string;
  key: string;
  /** 默认 "utf8" */
  inputEncoding?: CodecInputEncoding;
  /** 默认 "utf8" */
  keyEncoding?: CodecInputEncoding;
  /** 默认 "hex" */
  outputEncoding?: Exclude<CodecOutputEncoding, "utf8">;
}

export interface CryptoHmacResult {
  mac: string;
  algorithm: CryptoHmacAlgorithm;
  outputEncoding: Exclude<CodecOutputEncoding, "utf8">;
  byteLength: number;
}

export interface CodecCompressOptions {
  /** 默认 "gzip" */
  algorithm?: CodecCompressionAlgorithm;
  data: string;
  /** 默认 "utf8" */
  inputEncoding?: CodecInputEncoding;
  /** 默认 "base64" */
  outputEncoding?: Exclude<CodecOutputEncoding, "utf8">;
  /** 压缩级别 0–9（默认 6） */
  level?: number;
}

export interface CodecDecompressOptions {
  /** 默认 "gzip" */
  algorithm?: CodecCompressionAlgorithm;
  data: string;
  /** 默认 "base64" */
  inputEncoding?: CodecInputEncoding;
  /** 默认 "utf8" */
  outputEncoding?: CodecOutputEncoding;
}

export interface CodecTransformResult {
  data: string;
  algorithm: CodecCompressionAlgorithm;
  outputEncoding: CodecOutputEncoding;
  inputBytes: number;
  outputBytes: number;
}
