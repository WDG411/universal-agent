import { webcrypto } from 'node:crypto';
import { beforeAll, describe, expect, it } from 'vitest';
import {
  base64ToBytes,
  isEncryptedSecretEnvelope,
  sealSecretEnvelopeWithSpki,
  SecretTransportError,
  SecretTransportManager,
} from './secretTransport';

beforeAll(() => {
  if (!globalThis.crypto?.subtle) {
    Object.defineProperty(globalThis, 'crypto', {
      value: webcrypto,
      configurable: true,
    });
  }
});

describe('SecretTransportManager (SEC-02)', () => {
  it('generates RSA-OAEP-2048 SPKI public key and decrypts enc:v1 hybrid envelopes', async () => {
    const manager = new SecretTransportManager();
    const pubkeyHeader = await manager.getClientPubkeyHeader();

    expect(pubkeyHeader.length).toBeGreaterThan(300);
    expect(base64ToBytes(pubkeyHeader).byteLength).toBeGreaterThanOrEqual(290);

    const secret = 'P@ssw0rd-中文凭据-2026!';
    const envelope = await sealSecretEnvelopeWithSpki(pubkeyHeader, secret);
    expect(isEncryptedSecretEnvelope(envelope)).toBe(true);

    const decrypted = await manager.decryptEnvelope(envelope);
    expect(decrypted).toBe(secret);
  });

  it('rejects plaintext or non-enc:v1 payloads fail-closed', async () => {
    const manager = new SecretTransportManager();
    await expect(manager.decryptEnvelope('plaintext-password')).rejects.toThrow(
      SecretTransportError,
    );
    await expect(manager.decryptEnvelope('enc:v2:abc')).rejects.toThrow(SecretTransportError);
  });

  it('fails decryption after ephemeral keypair rotation or tampered ciphertext', async () => {
    const manager = new SecretTransportManager();
    const pubkey = await manager.getClientPubkeyHeader();
    const envelope = await sealSecretEnvelopeWithSpki(pubkey, 'secret-token');

    const tampered = `${envelope.slice(0, -4)}AAAA`;
    await expect(manager.decryptEnvelope(tampered)).rejects.toThrow(SecretTransportError);

    manager.rotateKeyPair();
    await expect(manager.decryptEnvelope(envelope)).rejects.toThrow(SecretTransportError);
  });
});
