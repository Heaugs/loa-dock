import { createPrivateKey, createPublicKey, generateKeyPairSync, sign, verify } from "node:crypto";
import { readFileSync, writeFileSync } from "node:fs";

const usage = `Usage:
  node scripts/ed25519-release.mjs keygen --out <private-key.pem>
  node scripts/ed25519-release.mjs sign --in <file> --out <sig-file> [--key-file <private-key.pem>]
  node scripts/ed25519-release.mjs verify --in <file> --sig <sig-file> --pubkey <64-hex>

Keep private keys outside the repository in a directory only you can access.`;
const [command, ...args] = process.argv.slice(2);
const required = {
  keygen: ["--out"],
  sign: ["--in", "--out"],
  verify: ["--in", "--sig", "--pubkey"],
};

function main() {
  if (!command || command === "--help") {
    console.log(usage);
    return;
  }
  if (!Object.hasOwn(required, command)) throw new Error(usage);

  const options = new Map();
  for (let i = 0; i < args.length; i += 2) {
    const [name, value] = args.slice(i, i + 2);
    const allowed = required[command].includes(name) || (command === "sign" && name === "--key-file");
    if (!allowed || !value || value.startsWith("--") || options.has(name)) throw new Error(usage);
    options.set(name, value);
  }
  if (required[command].some((name) => !options.has(name))) throw new Error(usage);

  if (command === "keygen") {
    const { privateKey, publicKey } = generateKeyPairSync("ed25519");
    const pem = privateKey.export({ format: "pem", type: "pkcs8" });
    writeFileSync(options.get("--out"), pem, { flag: "wx", mode: 0o600 });
    const publicHex = publicKey.export({ format: "der", type: "spki" }).subarray(-32).toString("hex");
    console.log(publicHex);
    console.log("Store the complete private PEM in the GitHub Actions secret LOA_DOCK_SIGNING_KEY.");
    console.log("Set the GitHub Actions variable LOA_DOCK_UPDATE_PUBKEY to the public hex printed above.");
    return;
  }

  if (command === "sign") {
    const keyFile = options.get("--key-file");
    const pem = keyFile ? readFileSync(keyFile) : process.env.LOA_DOCK_SIGNING_KEY;
    if (!pem || !pem.length) throw new Error("Set LOA_DOCK_SIGNING_KEY to the private PEM or supply --key-file.");
    const key = createPrivateKey(pem);
    if (key.asymmetricKeyType !== "ed25519") throw new Error("An Ed25519 private key is required.");
    const signature = sign(null, readFileSync(options.get("--in")), key);
    writeFileSync(options.get("--out"), signature.toString("hex"));
    return;
  }

  const hex = options.get("--pubkey");
  if (hex.length !== 64 || /[^a-fA-F0-9]/.test(hex)) throw new Error("Expected a 64-digit hex Ed25519 public key.");
  // Ed25519 SubjectPublicKeyInfo header for a raw 32-byte public key.
  const key = createPublicKey({
    key: Buffer.from("302a300506032b6570032100" + hex, "hex"),
    format: "der",
    type: "spki",
  });
  const signature = readFileSync(options.get("--sig"), "utf8").replace(/^[ \t\n\r\f\v]+|[ \t\n\r\f\v]+$/g, "");
  if (signature.length !== 128 || /[^a-fA-F0-9]/.test(signature)) {
    throw new Error("Expected a 128-digit hex Ed25519 signature.");
  }
  if (!verify(null, readFileSync(options.get("--in")), key, Buffer.from(signature, "hex"))) {
    throw new Error("Signature does not verify with the supplied public key.");
  }
}

try {
  main();
} catch (error) {
  console.error(error.message);
  process.exitCode = 1;
}
