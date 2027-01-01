#!/usr/bin/env node
// Signs updater artifacts with the Minisign key Tauri generated.
//
// `pnpm tauri signer sign --app-version <ver> <artifact>` needs the Tauri CLI
// and its dependency tree. Release packaging only needs the Minisign algorithm,
// so this script implements it with Node built-ins and writes the same base64
// text box to `<artifact>.sig` that Tauri's updater verifies.

import { createHash, createPrivateKey, createPublicKey, randomBytes, scryptSync, sign, timingSafeEqual } from "node:crypto";
import { readFileSync, realpathSync, writeFileSync } from "node:fs";
import path from "node:path";
import { pathToFileURL } from "node:url";

const SECRET_KEY_LENGTH = 158;
const SECRET_KEY_PAYLOAD_LENGTH = 104;
const SIGNATURE_ALGORITHM_ED = Buffer.from("ED", "ascii");
const PKCS8_ED25519_PREFIX = Buffer.from("302e020100300506032b657004220420", "hex");

const BLAKE2B_MASK = (1n << 64n) - 1n;
const BLAKE2B_IV = [
  0x6a09e667f3bcc908n,
  0xbb67ae8584caa73bn,
  0x3c6ef372fe94f82bn,
  0xa54ff53a5f1d36f1n,
  0x510e527fade682d1n,
  0x9b05688c2b3e6c1fn,
  0x1f83d9abfb41bd6bn,
  0x5be0cd19137e2179n,
];
const BLAKE2B_SIGMA = [
  [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
  [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
  [11, 8, 12, 0, 5, 2, 15, 13, 10, 14, 3, 6, 7, 1, 9, 4],
  [7, 9, 3, 1, 13, 12, 11, 14, 2, 6, 5, 10, 4, 0, 15, 8],
  [9, 0, 5, 7, 2, 4, 10, 15, 14, 1, 11, 12, 6, 8, 3, 13],
  [2, 12, 6, 10, 0, 11, 8, 3, 4, 13, 7, 5, 15, 14, 1, 9],
  [12, 5, 1, 15, 14, 13, 4, 10, 0, 7, 6, 3, 9, 2, 8, 11],
  [13, 11, 7, 14, 12, 1, 3, 9, 5, 0, 15, 4, 8, 6, 2, 10],
  [6, 15, 14, 9, 11, 3, 0, 8, 12, 2, 13, 7, 1, 4, 10, 5],
  [10, 2, 8, 4, 7, 6, 1, 5, 15, 11, 9, 14, 3, 12, 13, 0],
  [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
  [14, 10, 4, 8, 9, 15, 13, 6, 1, 12, 0, 2, 11, 7, 5, 3],
];

/// Rotates a 64-bit unsigned value right by `bits`.
function rotr64(value, bits) {
  return ((value >> bits) | (value << (64n - bits))) & BLAKE2B_MASK;
}

/// Mixes four lanes of the BLAKE2b working state with two message words.
function mixLane(v, a, b, c, d, x, y) {
  let va = v[a];
  let vb = v[b];
  let vc = v[c];
  let vd = v[d];
  va = (va + vb + x) & BLAKE2B_MASK;
  vd = rotr64(vd ^ va, 32n);
  vc = (vc + vd) & BLAKE2B_MASK;
  vb = rotr64(vb ^ vc, 24n);
  va = (va + vb + y) & BLAKE2B_MASK;
  vd = rotr64(vd ^ va, 16n);
  vc = (vc + vd) & BLAKE2B_MASK;
  vb = rotr64(vb ^ vc, 63n);
  v[a] = va;
  v[b] = vb;
  v[c] = vc;
  v[d] = vd;
}

/// Compresses one 128-byte BLAKE2b block into the state with the total byte
/// counter `counter`.
function compressBlock(state, block, counter, isFinal) {
  const v = new Array(16);
  for (let i = 0; i < 8; i += 1) {
    v[i] = state[i];
    v[i + 8] = BLAKE2B_IV[i];
  }
  v[12] ^= BigInt(counter) & BLAKE2B_MASK;
  if (isFinal) {
    v[14] ^= BLAKE2B_MASK;
  }
  const m = new Array(16);
  for (let i = 0; i < 16; i += 1) {
    m[i] = block.readBigUInt64LE(i * 8);
  }
  for (let round = 0; round < 12; round += 1) {
    const s = BLAKE2B_SIGMA[round];
    mixLane(v, 0, 4, 8, 12, m[s[0]], m[s[1]]);
    mixLane(v, 1, 5, 9, 13, m[s[2]], m[s[3]]);
    mixLane(v, 2, 6, 10, 14, m[s[4]], m[s[5]]);
    mixLane(v, 3, 7, 11, 15, m[s[6]], m[s[7]]);
    mixLane(v, 0, 5, 10, 15, m[s[8]], m[s[9]]);
    mixLane(v, 1, 6, 11, 12, m[s[10]], m[s[11]]);
    mixLane(v, 2, 7, 8, 13, m[s[12]], m[s[13]]);
    mixLane(v, 3, 4, 9, 14, m[s[14]], m[s[15]]);
  }
  for (let i = 0; i < 8; i += 1) {
    state[i] ^= v[i] ^ v[i + 8];
  }
}

/// Computes the 32-byte BLAKE2b-256 digest of `data` (RFC 7693).
///
/// Node's OpenSSL binding exposes BLAKE2b-512 but not the 256-bit variant, and
/// Minisign secret keys store a BLAKE2b-256 checksum.
export function blake2b256(data) {
  const input = Buffer.isBuffer(data) ? data : Buffer.from(data);
  const state = BLAKE2B_IV.slice();
  // Parameter block: digest length 32, no key, fanout 1, depth 1.
  state[0] ^= 0x01010000n ^ 32n;

  let offset = 0;
  if (input.length === 0) {
    compressBlock(state, Buffer.alloc(128), 0, true);
  } else {
    while (offset + 128 < input.length) {
      compressBlock(state, input.subarray(offset, offset + 128), offset + 128, false);
      offset += 128;
    }
    const block = Buffer.alloc(128);
    input.copy(block, 0, offset);
    compressBlock(state, block, input.length, true);
  }

  const out = Buffer.alloc(64);
  for (let i = 0; i < 8; i += 1) {
    out.writeBigUInt64LE(state[i] & BLAKE2B_MASK, i * 8);
  }
  return out.subarray(0, 32);
}

/// Mirrors libsodium's `pickparams` so scrypt derives the same keystream as
/// Tauri's Minisign signer from the opslimit and memlimit in the secret key.
export function scryptParams(opslimitValue, memlimitValue) {
  const opslimit = typeof opslimitValue === "bigint" ? opslimitValue : BigInt(opslimitValue);
  const memlimit = typeof memlimitValue === "bigint" ? memlimitValue : BigInt(memlimitValue);
  const r = 8;
  let N;
  let p;
  if (opslimit < memlimit / 32n) {
    p = 1;
    const maxN = opslimit / BigInt(r * 4);
    let logN = 1;
    while (logN < 63 && (1n << BigInt(logN)) <= maxN / 2n) {
      logN += 1;
    }
    N = Number(1n << BigInt(logN));
  } else {
    const maxN = memlimit / BigInt(r * 128);
    let logN = 1;
    while (logN < 63 && (1n << BigInt(logN)) <= maxN / 2n) {
      logN += 1;
    }
    N = Number(1n << BigInt(logN));
    const maxrp = opslimit / 4n / BigInt(N);
    p = Math.max(1, Number(maxrp / BigInt(r)));
  }
  return { N, r, p };
}

/// Derives the 104-byte XOR keystream that protects the secret key payload.
function deriveKeystream(password, salt, opslimit, memlimit) {
  const { N, r, p } = scryptParams(opslimit, memlimit);
  const maxmem = Math.max(128 * N * r + 1024 * 1024, Number(memlimit) * 2);
  return scryptSync(Buffer.from(password, "utf8"), salt, SECRET_KEY_PAYLOAD_LENGTH, {
    N,
    r,
    p,
    maxmem,
  });
}

/// Finds and decodes the 158-byte Minisign secret key from either a raw text
/// box, a base64-wrapped text box, or a bare base64 key line.
function decodeSecretKeyBytes(keyInput) {
  const raw = Buffer.isBuffer(keyInput) ? keyInput.toString("utf8") : String(keyInput ?? "");
  const trimmed = raw.trim();
  if (trimmed.length === 0) {
    throw new Error("The Minisign secret key is empty.");
  }

  const texts = [];
  if (trimmed.includes("untrusted comment:")) {
    texts.push(trimmed);
  } else {
    if (/^[A-Za-z0-9+/=\s]+$/.test(trimmed)) {
      const decoded = Buffer.from(trimmed, "base64").toString("utf8");
      if (decoded.includes("untrusted comment:")) {
        texts.push(decoded);
      }
    }
    texts.push(trimmed);
  }

  for (const text of texts) {
    const lines = text
      .split(/\r?\n/)
      .map((line) => line.trim())
      .filter((line) => line.length > 0);
    const candidates =
      lines.length > 0 && lines[0].startsWith("untrusted comment:") ? lines.slice(1) : lines;
    for (const candidate of candidates) {
      if (!/^[A-Za-z0-9+/]+={0,2}$/.test(candidate)) continue;
      const bytes = Buffer.from(candidate, "base64");
      if (
        bytes.length === SECRET_KEY_LENGTH &&
        bytes[0] === 0x45 &&
        bytes[1] === 0x64 &&
        bytes[4] === 0x42 &&
        bytes[5] === 0x32
      ) {
        return bytes;
      }
    }
  }
  throw new Error("The Minisign secret key is malformed or not an Ed25519 Minisign key.");
}

/// Decrypts and validates a Minisign secret key, returning its key id, seed,
/// public key and a Node private key handle.
///
/// The error for a bad password or corrupted payload never includes the
/// password or any key material.
export function decodeSecretKey(keyInput, password = "") {
  const keyBytes = decodeSecretKeyBytes(keyInput);
  const sigAlg = keyBytes.subarray(0, 2);
  const kdfAlg = keyBytes.subarray(2, 4);
  const salt = Buffer.from(keyBytes.subarray(6, 38));
  const opslimit = keyBytes.readBigUInt64LE(38);
  const memlimit = keyBytes.readBigUInt64LE(46);
  const encryptedPayload = keyBytes.subarray(54, SECRET_KEY_LENGTH);

  let payload;
  if (kdfAlg[0] === 0x53 && kdfAlg[1] === 0x63) {
    const keystream = deriveKeystream(password, salt, opslimit, memlimit);
    payload = Buffer.alloc(SECRET_KEY_PAYLOAD_LENGTH);
    for (let i = 0; i < SECRET_KEY_PAYLOAD_LENGTH; i += 1) {
      payload[i] = encryptedPayload[i] ^ keystream[i];
    }
  } else if (kdfAlg[0] === 0x00 && kdfAlg[1] === 0x00) {
    payload = Buffer.from(encryptedPayload);
  } else {
    throw new Error("The Minisign secret key uses an unsupported key derivation algorithm.");
  }

  const keyId = Buffer.from(payload.subarray(0, 8));
  const secretSeed = Buffer.from(payload.subarray(8, 40));
  const publicKey = Buffer.from(payload.subarray(40, 72));
  const checksum = payload.subarray(72, 104);
  const expectedChecksum = blake2b256(
    Buffer.concat([sigAlg, keyId, secretSeed, publicKey]),
  );
  if (!timingSafeEqual(expectedChecksum, checksum)) {
    throw new Error("Wrong password or corrupted signing key.");
  }

  let privateKey;
  try {
    privateKey = createPrivateKey({
      key: Buffer.concat([PKCS8_ED25519_PREFIX, secretSeed]),
      format: "der",
      type: "pkcs8",
    });
  } catch {
    throw new Error("Wrong password or corrupted signing key.");
  }
  const spki = createPublicKey(privateKey).export({ format: "der", type: "spki" });
  const derivedPublicKey = Buffer.from(spki.subarray(spki.length - 32));
  if (!timingSafeEqual(derivedPublicKey, publicKey)) {
    throw new Error("Wrong password or corrupted signing key.");
  }

  return { keyId, secretSeed, publicKey, privateKey };
}

/// Signs `bytes` with a decoded Minisign key in the prehashed `ED` format and
/// returns both the Minisign text box and its Tauri base64 encoding.
export function signBytes(bytes, key, options = {}) {
  const {
    fileName = "artifact",
    appVersion = "",
    timestamp = Math.floor(Date.now() / 1000),
  } = options;
  const data = Buffer.isBuffer(bytes) ? bytes : Buffer.from(bytes);
  const prehash = createHash("blake2b512").update(data).digest();
  const sig = sign(null, prehash, key.privateKey);
  const line2 = Buffer.concat([SIGNATURE_ALGORITHM_ED, key.keyId, sig]);

  let trustedComment = `timestamp:${timestamp}\tfile:${fileName}`;
  if (appVersion !== undefined && appVersion !== null && String(appVersion).length > 0) {
    trustedComment += `\tversion:${appVersion}`;
  }
  const globalSignature = sign(
    null,
    Buffer.concat([sig, Buffer.from(trustedComment, "utf8")]),
    key.privateKey,
  );

  const textBox = `${[
    "untrusted comment: signature from minisign secret key",
    line2.toString("base64"),
    `trusted comment: ${trustedComment}`,
    globalSignature.toString("base64"),
  ].join("\n")}\n`;
  const signature = Buffer.from(textBox, "utf8").toString("base64");

  return {
    textBox,
    signature,
    line2,
    trustedComment,
    sig,
    globalSig: globalSignature,
  };
}

/// Signs the file at `artifactPath` and writes `<artifactPath>.sig`.
export function signFile(artifactPath, key, options = {}) {
  const bytes = readFileSync(artifactPath);
  const result = signBytes(bytes, key, {
    fileName: path.basename(artifactPath),
    ...options,
  });
  const sigPath = `${artifactPath}.sig`;
  writeFileSync(sigPath, result.signature, "utf8");
  return { ...result, sigPath };
}

/// Builds a Minisign secret key text box for tests and local fixture creation.
///
/// `secretSeed` must be 32 bytes; the public key is derived from it when not
/// supplied. `unencrypted` selects the legacy `\0\0` KDF used by `minisign -W`.
export function buildTestSecretKeyBox(options = {}) {
  const {
    secretSeed,
    publicKey: suppliedPublicKey,
    keyId: suppliedKeyId,
    password = "",
    unencrypted = false,
    wrapBase64 = true,
    opslimit = 1048576n,
    memlimit = 33554432n,
  } = options;
  if (!Buffer.isBuffer(secretSeed) || secretSeed.length !== 32) {
    throw new Error("buildTestSecretKeyBox requires a 32-byte secretSeed Buffer.");
  }
  const privateKey = createPrivateKey({
    key: Buffer.concat([PKCS8_ED25519_PREFIX, secretSeed]),
    format: "der",
    type: "pkcs8",
  });
  const spki = createPublicKey(privateKey).export({ format: "der", type: "spki" });
  const derivedPublicKey = Buffer.from(spki.subarray(spki.length - 32));
  const publicKey = suppliedPublicKey
    ? Buffer.from(suppliedPublicKey)
    : derivedPublicKey;
  const keyId = suppliedKeyId ? Buffer.from(suppliedKeyId) : randomBytes(8);
  if (keyId.length !== 8) {
    throw new Error("buildTestSecretKeyBox requires an 8-byte keyId Buffer.");
  }

  const sigAlg = Buffer.from("Ed", "ascii");
  const checksum = blake2b256(Buffer.concat([sigAlg, keyId, secretSeed, publicKey]));
  const plaintext = Buffer.concat([keyId, secretSeed, publicKey, checksum]);

  const headerLength = 6 + 32 + 8 + 8;
  const keyBytes = Buffer.alloc(SECRET_KEY_LENGTH);
  sigAlg.copy(keyBytes, 0);
  let payload;
  if (unencrypted) {
    keyBytes.write("B2", 4, "ascii");
    payload = plaintext;
  } else {
    keyBytes.write("Sc", 2, "ascii");
    keyBytes.write("B2", 4, "ascii");
    const salt = randomBytes(32);
    salt.copy(keyBytes, 6);
    keyBytes.writeBigUInt64LE(BigInt(opslimit), 38);
    keyBytes.writeBigUInt64LE(BigInt(memlimit), 46);
    const keystream = deriveKeystream(password, salt, BigInt(opslimit), BigInt(memlimit));
    payload = Buffer.alloc(SECRET_KEY_PAYLOAD_LENGTH);
    for (let i = 0; i < SECRET_KEY_PAYLOAD_LENGTH; i += 1) {
      payload[i] = plaintext[i] ^ keystream[i];
    }
  }
  payload.copy(keyBytes, headerLength);

  const textBox = `untrusted comment: minisign encrypted secret key\n${keyBytes.toString("base64")}\n`;
  return wrapBase64 ? Buffer.from(textBox, "utf8").toString("base64") : textBox;
}

/// Parses CLI arguments for the signer.
function parseArgs(argv) {
  let appVersion = "";
  let artifact = null;
  for (let i = 0; i < argv.length; i += 1) {
    const arg = argv[i];
    if (arg === "--app-version") {
      if (i + 1 >= argv.length) {
        throw new Error("--app-version requires a value.");
      }
      appVersion = argv[(i += 1)];
    } else if (arg.startsWith("--app-version=")) {
      appVersion = arg.slice("--app-version=".length);
    } else if (arg.startsWith("-")) {
      throw new Error(`Unknown option '${arg}'.`);
    } else if (artifact === null) {
      artifact = arg;
    } else {
      throw new Error("Expected exactly one artifact path.");
    }
  }
  if (artifact === null) {
    throw new Error("Usage: sign-artifact.mjs [--app-version <ver>] <artifact>");
  }
  return { appVersion, artifact };
}

/// Loads the secret key from the Tauri signing environment variables.
function loadSecretKeyFromEnv(env) {
  const inline = env.TAURI_SIGNING_PRIVATE_KEY ?? "";
  const keyPath = env.TAURI_SIGNING_PRIVATE_KEY_PATH ?? "";
  if (inline.trim().length > 0) {
    return inline;
  }
  if (keyPath.trim().length > 0) {
    try {
      return readFileSync(keyPath, "utf8");
    } catch {
      throw new Error("Cannot read the signing key file named by TAURI_SIGNING_PRIVATE_KEY_PATH.");
    }
  }
  throw new Error(
    "TAURI_SIGNING_PRIVATE_KEY and TAURI_SIGNING_PRIVATE_KEY_PATH are both empty; cannot sign the artifact.",
  );
}

/// Runs the CLI and returns the signing result.
function runCli(argv = process.argv.slice(2), env = process.env) {
  const { appVersion, artifact } = parseArgs(argv);
  const keyInput = loadSecretKeyFromEnv(env);
  const password = env.TAURI_SIGNING_PRIVATE_KEY_PASSWORD ?? "";
  const key = decodeSecretKey(keyInput, password);
  return signFile(artifact, key, { appVersion });
}

/// Compares the real path of argv[1] with this module so imports never sign.
function isMainModule() {
  if (!process.argv[1]) return false;
  try {
    return pathToFileURL(realpathSync(process.argv[1])).href === import.meta.url;
  } catch {
    return false;
  }
}

if (isMainModule()) {
  try {
    const result = runCli();
    process.stdout.write(`Signed ${path.basename(result.sigPath, ".sig")}.\n`);
  } catch (error) {
    const message = error instanceof Error ? error.message : String(error);
    process.stderr.write(`sign-artifact: ${message}\n`);
    process.exitCode = 1;
  }
}
