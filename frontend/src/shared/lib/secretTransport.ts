const ENVELOPE_PREFIX = 'enc:v1:';
const RSA_KEY_BITS = 2048;
const RSA_PUBLIC_EXPONENT = new Uint8Array([0x01, 0x00, 0x01]);

interface HybridEnvelopePayload {
  ek: string;
  iv: string;
  ct: string;
}

export class SecretTransportError extends Error {
  readonly code: string;

  constructor(code: string, message: string) {
    super(message);
    this.name = 'SecretTransportError';
    this.code = code;
  }
}

function getSubtleCrypto(): SubtleCrypto {
  const subtle = globalThis.crypto?.subtle;
  if (!subtle) {
    throw new SecretTransportError(
      'WEBCRYPTO_UNAVAILABLE',
      '当前运行环境不支持 WebCrypto SubtleCrypto',
    );
  }
  return subtle;
}

export function bytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  const chunkSize = 0x8000;
  for (let i = 0; i < bytes.length; i += chunkSize) {
    const slice = bytes.subarray(i, i + chunkSize);
    binary += String.fromCharCode(...slice);
  }
  return btoa(binary);
}

export function base64ToBytes(encoded: string): Uint8Array<ArrayBuffer> {
  const normalized = encoded.trim();
  if (!normalized) {
    throw new SecretTransportError('INVALID_BASE64', '空 Base64 数据');
  }
  try {
    const binary = atob(normalized);
    const buffer = new ArrayBuffer(binary.length);
    const bytes = new Uint8Array(buffer);
    for (let i = 0; i < binary.length; i += 1) {
      bytes[i] = binary.charCodeAt(i);
    }
    return bytes;
  } catch {
    throw new SecretTransportError('INVALID_BASE64', 'Base64 解码失败');
  }
}

function parseEnvelopePayload(envelope: string): HybridEnvelopePayload {
  if (!envelope.startsWith(ENVELOPE_PREFIX)) {
    throw new SecretTransportError(
      'INVALID_ENVELOPE_PREFIX',
      '凭据密文缺少 enc:v1: 前缀，拒绝明文回退',
    );
  }
  const encodedBody = envelope.slice(ENVELOPE_PREFIX.length);
  const bodyBytes = base64ToBytes(encodedBody);
  const jsonText = new TextDecoder().decode(bodyBytes);
  let parsed: unknown;
  try {
    parsed = JSON.parse(jsonText);
  } catch {
    throw new SecretTransportError('INVALID_ENVELOPE_JSON', '信封载荷 JSON 解析失败');
  }
  if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed)) {
    throw new SecretTransportError('INVALID_ENVELOPE_BODY', '信封载荷格式无效');
  }
  const record = parsed as Record<string, unknown>;
  if (
    typeof record.ek !== 'string' ||
    typeof record.iv !== 'string' ||
    typeof record.ct !== 'string'
  ) {
    throw new SecretTransportError('MISSING_ENVELOPE_FIELDS', '信封缺少 ek/iv/ct 字段');
  }
  return {
    ek: record.ek,
    iv: record.iv,
    ct: record.ct,
  };
}

export function isEncryptedSecretEnvelope(value: unknown): value is string {
  return typeof value === 'string' && value.startsWith(ENVELOPE_PREFIX);
}

export class SecretTransportManager {
  private keyPairPromise: Promise<CryptoKeyPair> | null = null;
  private exportedPubkeyCache: string | null = null;

  async ensureKeyPair(): Promise<CryptoKeyPair> {
    if (!this.keyPairPromise) {
      const subtle = getSubtleCrypto();
      this.keyPairPromise = subtle.generateKey(
        {
          name: 'RSA-OAEP',
          modulusLength: RSA_KEY_BITS,
          publicExponent: RSA_PUBLIC_EXPONENT,
          hash: 'SHA-256',
        },
        false,
        ['encrypt', 'decrypt'],
      );
    }
    return this.keyPairPromise;
  }

  async getClientPubkeyHeader(): Promise<string> {
    if (this.exportedPubkeyCache) {
      return this.exportedPubkeyCache;
    }
    const subtle = getSubtleCrypto();
    const pair = await this.ensureKeyPair();
    const spki = await subtle.exportKey('spki', pair.publicKey);
    this.exportedPubkeyCache = bytesToBase64(new Uint8Array(spki));
    return this.exportedPubkeyCache;
  }

  async decryptEnvelope(envelope: string): Promise<string> {
    const subtle = getSubtleCrypto();
    const pair = await this.ensureKeyPair();
    const { ek, iv, ct } = parseEnvelopePayload(envelope);

    const encryptedKeyBytes = base64ToBytes(ek);
    const ivBytes = base64ToBytes(iv);
    const cipherBytes = base64ToBytes(ct);

    if (ivBytes.byteLength !== 12) {
      throw new SecretTransportError('INVALID_IV_LENGTH', 'AES-GCM IV 长度必须为 12 字节');
    }

    let rawDek: ArrayBuffer;
    try {
      rawDek = await subtle.decrypt({ name: 'RSA-OAEP' }, pair.privateKey, encryptedKeyBytes);
    } catch {
      throw new SecretTransportError('RSA_DECRYPT_FAILED', 'RSA-OAEP 解密会话密钥失败');
    }

    if (rawDek.byteLength !== 32) {
      throw new SecretTransportError('INVALID_DEK_LENGTH', '会话密钥长度必须为 256 位');
    }

    const aesKey = await subtle.importKey('raw', rawDek, { name: 'AES-GCM' }, false, ['decrypt']);

    let plainBuffer: ArrayBuffer;
    try {
      plainBuffer = await subtle.decrypt({ name: 'AES-GCM', iv: ivBytes }, aesKey, cipherBytes);
    } catch {
      throw new SecretTransportError('AES_DECRYPT_FAILED', 'AES-256-GCM 解密或完整性校验失败');
    }

    return new TextDecoder().decode(plainBuffer);
  }

  rotateKeyPair(): void {
    this.keyPairPromise = null;
    this.exportedPubkeyCache = null;
  }
}

export async function sealSecretEnvelopeWithSpki(
  spkiBase64: string,
  plaintext: string,
): Promise<string> {
  const subtle = getSubtleCrypto();
  const spkiBytes = base64ToBytes(spkiBase64);
  const publicKey = await subtle.importKey(
    'spki',
    spkiBytes,
    { name: 'RSA-OAEP', hash: 'SHA-256' },
    false,
    ['encrypt'],
  );

  const dekBytes = new Uint8Array(new ArrayBuffer(32));
  const ivBytes = new Uint8Array(new ArrayBuffer(12));
  globalThis.crypto.getRandomValues(dekBytes);
  globalThis.crypto.getRandomValues(ivBytes);

  const aesKey = await subtle.importKey('raw', dekBytes, { name: 'AES-GCM' }, false, ['encrypt']);
  const plainBytes = new TextEncoder().encode(plaintext);
  const cipherBuffer = await subtle.encrypt({ name: 'AES-GCM', iv: ivBytes }, aesKey, plainBytes);
  const encryptedDek = await subtle.encrypt({ name: 'RSA-OAEP' }, publicKey, dekBytes);

  const bodyJson = JSON.stringify({
    ek: bytesToBase64(new Uint8Array(encryptedDek)),
    iv: bytesToBase64(ivBytes),
    ct: bytesToBase64(new Uint8Array(cipherBuffer)),
  });

  return `${ENVELOPE_PREFIX}${bytesToBase64(new TextEncoder().encode(bodyJson))}`;
}

export const secretTransport = new SecretTransportManager();
