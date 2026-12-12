// 浏览器会话级临时密钥对（WebCrypto RSA-OAEP 2048 + AES-256-GCM），用于敏感凭据响应体密文传输与前端本地解密。
// 私钥以 extractable: false 仅驻留内存，零硬编码静态密钥，页面刷新即自动轮换。

const TRANSPORT_SECRET_PREFIX = 'enc:v1:';
export const CLIENT_PUBKEY_HEADER = 'X-Client-Pubkey';

export type DecryptSecretResult =
  | { ok: true; value: string | null }
  | { ok: false; reason: string };

interface EphemeralKeyPair {
  privateKey: CryptoKey;
  publicKeySpkiB64: string;
}

let keyPairPromise: Promise<EphemeralKeyPair | null> | null = null;

function bytesToBase64(bytes: Uint8Array): string {
  let binary = '';
  for (let i = 0; i < bytes.length; i += 1) {
    binary += String.fromCharCode(bytes[i]);
  }
  return btoa(binary);
}

function base64ToBytes(b64: string): Uint8Array {
  const binary = atob(b64);
  const bytes = new Uint8Array(binary.length);
  for (let i = 0; i < binary.length; i += 1) {
    bytes[i] = binary.charCodeAt(i);
  }
  return bytes;
}

function toArrayBuffer(bytes: Uint8Array): ArrayBuffer {
  return bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength) as ArrayBuffer;
}

function getOrCreateKeyPair(): Promise<EphemeralKeyPair | null> {
  if (typeof globalThis.crypto?.subtle === 'undefined') {
    return Promise.resolve(null);
  }
  if (!keyPairPromise) {
    keyPairPromise = (async () => {
      try {
        const pair = await globalThis.crypto.subtle.generateKey(
          {
            name: 'RSA-OAEP',
            modulusLength: 2048,
            publicExponent: new Uint8Array([1, 0, 1]),
            hash: 'SHA-256',
          },
          false,
          ['encrypt', 'decrypt'],
        );
        const spki = await globalThis.crypto.subtle.exportKey('spki', pair.publicKey);
        return {
          privateKey: pair.privateKey,
          publicKeySpkiB64: bytesToBase64(new Uint8Array(spki)),
        };
      } catch {
        keyPairPromise = null;
        return null;
      }
    })();
  }
  return keyPairPromise;
}

/** 登出或切换账号时立即丢弃内存中的会话级临时密钥对，防止跨会话复用。 */
export function resetTransportKeyPair(): void {
  keyPairPromise = null;
}

export function isTransportSecret(value: string | null | undefined): boolean {
  return typeof value === 'string' && value.startsWith(TRANSPORT_SECRET_PREFIX);
}

/** 生成用于请求头的客户端临时公钥（不支持 WebCrypto 的非安全上下文自动降级为空头）。 */
export async function getClientPubkeyHeaders(): Promise<Record<string, string>> {
  const pair = await getOrCreateKeyPair();
  if (!pair) return {};
  return { [CLIENT_PUBKEY_HEADER]: pair.publicKeySpkiB64 };
}

/** 解密后端使用客户端临时公钥封装的 `enc:v1:...` 混合密文；返回显式判别联合类型以区分空值与解密失败。 */
export async function decryptTransportSecret(value: string | null | undefined): Promise<DecryptSecretResult> {
  if (value === null || value === undefined) {
    return { ok: true, value: null };
  }
  if (!value.startsWith(TRANSPORT_SECRET_PREFIX)) {
    return { ok: true, value };
  }

  const pair = await getOrCreateKeyPair();
  if (!pair) {
    return {
      ok: false,
      reason: '当前浏览器环境不支持 WebCrypto 解密，请在 HTTPS 环境下刷新重试',
    };
  }

  const parts = value.slice(TRANSPORT_SECRET_PREFIX.length).split('.');
  if (parts.length !== 3) {
    return {
      ok: false,
      reason: '凭据密文格式异常，请刷新页面重新拉取后再编辑',
    };
  }

  try {
    const wrappedKey = base64ToBytes(parts[0]);
    const iv = base64ToBytes(parts[1]);
    const ciphertext = base64ToBytes(parts[2]);

    const rawAesKey = await globalThis.crypto.subtle.decrypt(
      { name: 'RSA-OAEP' },
      pair.privateKey,
      toArrayBuffer(wrappedKey),
    );
    const aesKey = await globalThis.crypto.subtle.importKey(
      'raw',
      rawAesKey,
      { name: 'AES-GCM' },
      false,
      ['decrypt'],
    );
    const plainBuffer = await globalThis.crypto.subtle.decrypt(
      { name: 'AES-GCM', iv: toArrayBuffer(iv) },
      aesKey,
      toArrayBuffer(ciphertext),
    );
    return { ok: true, value: new TextDecoder().decode(plainBuffer) };
  } catch {
    return {
      ok: false,
      reason: '凭据解密失败（会话密钥可能已失效），请刷新页面后重试',
    };
  }
}
