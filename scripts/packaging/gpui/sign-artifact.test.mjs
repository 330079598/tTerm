import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import {
  createHash,
  createPrivateKey,
  createPublicKey,
  randomBytes,
  verify,
} from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, rmSync, writeFileSync } from "node:fs";
import os from "node:os";
import path from "node:path";
import test from "node:test";
import { fileURLToPath } from "node:url";

import {
  blake2b256,
  buildTestSecretKeyBox,
  decodeSecretKey,
  scryptParams,
  signBytes,
} from "./sign-artifact.mjs";

const PKCS8_ED25519_PREFIX = Buffer.from("302e020100300506032b657004220420", "hex");
const CLI_PATH = fileURLToPath(new URL("./sign-artifact.mjs", import.meta.url));

function privateKeyFromSeed(seed) {
  return createPrivateKey({
    key: Buffer.concat([PKCS8_ED25519_PREFIX, seed]),
    format: "der",
    type: "pkcs8",
  });
}

function publicKeyFromSeed(seed) {
  return createPublicKey(privateKeyFromSeed(seed));
}

function verifySignaturePackage(bytes, packageResult, decodedKey, publicKey) {
  const line2 = Buffer.from(packageResult.line2);
  assert.equal(line2.length, 74);
  assert.equal(line2.subarray(0, 2).toString("ascii"), "ED");
  assert.deepEqual(line2.subarray(2, 10), decodedKey.keyId);
  const sig = line2.subarray(10, 74);

  const prehash = createHash("blake2b512").update(bytes).digest();
  assert.equal(verify(null, prehash, publicKey, sig), true);
  assert.equal(
    verify(
      null,
      Buffer.concat([sig, Buffer.from(packageResult.trustedComment, "utf8")]),
      publicKey,
      packageResult.globalSig,
    ),
    true,
  );

  const decodedBox = Buffer.from(packageResult.signature, "base64").toString("utf8");
  assert.equal(decodedBox, packageResult.textBox);
  const lines = decodedBox.trimEnd().split("\n");
  assert.equal(lines.length, 4);
  assert.equal(lines[0], "untrusted comment: signature from minisign secret key");
  assert.equal(lines[1], line2.toString("base64"));
  assert.equal(lines[2], `trusted comment: ${packageResult.trustedComment}`);
  assert.equal(lines[3], packageResult.globalSig.toString("base64"));
}

test("blake2b256 matches RFC 7693 test vectors", () => {
  assert.equal(
    blake2b256(Buffer.from("")).toString("hex"),
    "0e5751c026e543b2e8ab2eb06099daa1d1e5df47778f7787faab45cdf12fe3a8",
  );
  assert.equal(
    blake2b256(Buffer.from("abc")).toString("hex"),
    "bddd813c634239723171ef3fee98579b94964e3bb1cb3e427262c8c068d52319",
  );
  // Multi-block inputs exercise the 128-byte block counter and finalization.
  assert.equal(
    blake2b256(Buffer.alloc(257, 0x61)).toString("hex"),
    "496943de3c8b1458635ee30c15bb26cede6957abdd28f0a860cdaf967116c747",
  );
  assert.equal(
    blake2b256(Buffer.from(Array.from({ length: 256 }, (_, i) => i))).toString("hex"),
    "39a7eb9fedc19aabc83425c6755dd90e6f9d0c804964a1f4aaeea3b9fb599835",
  );
});

test("scryptParams reproduces libsodium pickparams for Tauri key limits", () => {
  assert.deepEqual(scryptParams(1048576n, 33554432n), { N: 32768, r: 8, p: 1 });
  assert.deepEqual(scryptParams(33554432n, 1073741824n), { N: 1048576, r: 8, p: 1 });
});

test("signs with a passwordless scrypt key in raw and base64 forms", () => {
  const secretSeed = randomBytes(32);
  const keyId = randomBytes(8);
  for (const wrapBase64 of [false, true]) {
    const keyBox = buildTestSecretKeyBox({ secretSeed, keyId, password: "", wrapBase64 });
    const decoded = decodeSecretKey(keyBox, "");
    const publicKey = publicKeyFromSeed(secretSeed);
    assert.deepEqual(decoded.keyId, keyId);
    assert.deepEqual(decoded.secretSeed, secretSeed);

    const artifact = Buffer.from("updater archive bytes with a passwordless key\n");
    const result = signBytes(artifact, decoded, {
      fileName: "App_0.8.3_aarch64.app.tar.gz",
      appVersion: "0.8.3",
      timestamp: 1700000000,
    });
    assert.equal(
      result.trustedComment,
      "timestamp:1700000000\tfile:App_0.8.3_aarch64.app.tar.gz\tversion:0.8.3",
    );
    verifySignaturePackage(artifact, result, decoded, publicKey);
  }
});

test("signs with a password-protected scrypt key in raw and base64 forms", () => {
  const secretSeed = randomBytes(32);
  const keyId = randomBytes(8);
  const password = "correct horse battery staple";
  for (const wrapBase64 of [false, true]) {
    const keyBox = buildTestSecretKeyBox({ secretSeed, keyId, password, wrapBase64 });
    const decoded = decodeSecretKey(keyBox, password);
    const publicKey = publicKeyFromSeed(secretSeed);
    assert.deepEqual(decoded.publicKey, publicKey.export({ format: "der", type: "spki" }).subarray(-32));

    const artifact = randomBytes(500);
    const result = signBytes(artifact, decoded, {
      fileName: "App_0.8.3_x64-setup.exe",
      appVersion: "0.8.3",
      timestamp: 1700000001,
    });
    verifySignaturePackage(artifact, result, decoded, publicKey);
  }
});

test("signs with an unencrypted zero-KDF key in raw and base64 forms", () => {
  const secretSeed = randomBytes(32);
  const keyId = randomBytes(8);
  for (const wrapBase64 of [false, true]) {
    const keyBox = buildTestSecretKeyBox({
      secretSeed,
      keyId,
      unencrypted: true,
      wrapBase64,
    });
    if (wrapBase64) {
      assert.ok(!keyBox.startsWith("untrusted comment:"));
      assert.ok(Buffer.from(keyBox, "base64").toString("utf8").startsWith("untrusted comment:"));
    } else {
      assert.ok(keyBox.startsWith("untrusted comment:"));
    }
    const decoded = decodeSecretKey(keyBox, "ignored password");
    const publicKey = publicKeyFromSeed(secretSeed);

    const artifact = Buffer.from("unencrypted key payload");
    const result = signBytes(artifact, decoded, {
      fileName: "App_0.8.3.AppImage",
      appVersion: "",
      timestamp: 1700000002,
    });
    assert.equal(result.trustedComment, "timestamp:1700000002\tfile:App_0.8.3.AppImage");
    verifySignaturePackage(artifact, result, decoded, publicKey);
  }
});

test("rejects a wrong password without leaking the password or key", () => {
  const secretSeed = randomBytes(32);
  const password = "the-real-password-9f3a";
  const wrongPassword = "the-wrong-password-7c2b";
  const keyBox = buildTestSecretKeyBox({ secretSeed, password, wrapBase64: false });
  const keyLine = keyBox.trim().split("\n")[1];

  decodeSecretKey(keyBox, password);

  assert.throws(
    () => decodeSecretKey(keyBox, wrongPassword),
    (error) => {
      assert.match(error.message, /Wrong password or corrupted signing key/);
      for (const secret of [
        password,
        wrongPassword,
        keyBox.trim(),
        keyLine,
        secretSeed.toString("hex"),
        secretSeed.toString("base64"),
      ]) {
        assert.equal(error.message.includes(secret), false);
      }
      return true;
    },
  );
});

function decodeSignatureFile(sigPath) {
  const encoded = readFileSync(sigPath, "utf8").trim();
  const textBox = Buffer.from(encoded, "base64").toString("utf8");
  const lines = textBox.trimEnd().split("\n");
  assert.equal(lines.length, 4);
  assert.equal(lines[0], "untrusted comment: signature from minisign secret key");
  assert.ok(lines[2].startsWith("trusted comment: "));
  const line2 = Buffer.from(lines[1], "base64");
  assert.equal(line2.length, 74);
  assert.equal(line2.subarray(0, 2).toString("ascii"), "ED");
  return {
    encoded,
    textBox,
    line2,
    keyId: line2.subarray(2, 10),
    sig: line2.subarray(10, 74),
    trustedComment: lines[2].slice("trusted comment: ".length),
    globalSig: Buffer.from(lines[3], "base64"),
  };
}

function assertCliSignature({ artifactPath, secretSeed, keyId, password, leakedValues }) {
  const sigPath = `${artifactPath}.sig`;
  assert.equal(existsSync(sigPath), true);
  const parsed = decodeSignatureFile(sigPath);
  assert.deepEqual(parsed.keyId, keyId);
  assert.ok(parsed.trustedComment.includes(`file:${path.basename(artifactPath)}`));
  assert.ok(parsed.trustedComment.includes("version:0.8.3"));

  const bytes = readFileSync(artifactPath);
  const prehash = createHash("blake2b512").update(bytes).digest();
  const publicKey = publicKeyFromSeed(secretSeed);
  assert.equal(verify(null, prehash, publicKey, parsed.sig), true);
  assert.equal(
    verify(
      null,
      Buffer.concat([parsed.sig, Buffer.from(parsed.trustedComment, "utf8")]),
      publicKey,
      parsed.globalSig,
    ),
    true,
  );

  for (const value of leakedValues) {
    assert.equal(parsed.textBox.includes(value), false);
  }
}

test("CLI signs an artifact with inline and file-backed keys", () => {
  const tempDir = mkdtempSync(path.join(os.tmpdir(), "sign-artifact-"));
  try {
    const secretSeed = randomBytes(32);
    const keyId = randomBytes(8);
    const password = "e2e-password-7f1d";
    const wrappedKeyBox = buildTestSecretKeyBox({
      secretSeed,
      keyId,
      password,
      wrapBase64: true,
    });
    const rawKeyBox = buildTestSecretKeyBox({
      secretSeed,
      keyId,
      password,
      wrapBase64: false,
    });
    const keyPath = path.join(tempDir, "minisign.key");
    writeFileSync(keyPath, rawKeyBox, "utf8");

    const artifactInline = path.join(tempDir, "App_0.8.3_aarch64.app.tar.gz");
    const artifactFile = path.join(tempDir, "App_0.8.3_x64-setup.exe");
    writeFileSync(artifactInline, randomBytes(400));
    writeFileSync(artifactFile, randomBytes(700));

    const leaked = [
      password,
      wrappedKeyBox,
      rawKeyBox.trim(),
      secretSeed.toString("hex"),
      secretSeed.toString("base64"),
    ];

    const inlineRun = spawnSync(
      process.execPath,
      [CLI_PATH, "--app-version", "0.8.3", artifactInline],
      {
        encoding: "utf8",
        env: {
          ...process.env,
          TAURI_SIGNING_PRIVATE_KEY: wrappedKeyBox,
          TAURI_SIGNING_PRIVATE_KEY_PATH: "",
          TAURI_SIGNING_PRIVATE_KEY_PASSWORD: password,
        },
      },
    );
    assert.equal(inlineRun.status, 0, inlineRun.stderr);
    for (const value of leaked) {
      assert.equal(inlineRun.stdout.includes(value), false);
      assert.equal(inlineRun.stderr.includes(value), false);
    }
    assertCliSignature({
      artifactPath: artifactInline,
      secretSeed,
      keyId,
      password,
      leakedValues: leaked,
    });

    const fileRun = spawnSync(
      process.execPath,
      [CLI_PATH, "--app-version", "0.8.3", artifactFile],
      {
        encoding: "utf8",
        env: {
          ...process.env,
          TAURI_SIGNING_PRIVATE_KEY: "",
          TAURI_SIGNING_PRIVATE_KEY_PATH: keyPath,
          TAURI_SIGNING_PRIVATE_KEY_PASSWORD: password,
        },
      },
    );
    assert.equal(fileRun.status, 0, fileRun.stderr);
    for (const value of leaked) {
      assert.equal(fileRun.stdout.includes(value), false);
      assert.equal(fileRun.stderr.includes(value), false);
    }
    assertCliSignature({
      artifactPath: artifactFile,
      secretSeed,
      keyId,
      password,
      leakedValues: leaked,
    });
  } finally {
    rmSync(tempDir, { recursive: true, force: true });
  }
});

test("CLI fails clearly when no signing key is configured", () => {
  const tempDir = mkdtempSync(path.join(os.tmpdir(), "sign-artifact-nokey-"));
  try {
    const artifactPath = path.join(tempDir, "artifact.bin");
    writeFileSync(artifactPath, "bytes");
    const run = spawnSync(process.execPath, [CLI_PATH, artifactPath], {
      encoding: "utf8",
      env: {
        ...process.env,
        TAURI_SIGNING_PRIVATE_KEY: "",
        TAURI_SIGNING_PRIVATE_KEY_PATH: "",
      },
    });
    assert.notEqual(run.status, 0);
    assert.match(run.stderr, /TAURI_SIGNING_PRIVATE_KEY/);
    assert.equal(existsSync(`${artifactPath}.sig`), false);
  } finally {
    rmSync(tempDir, { recursive: true, force: true });
  }
});
