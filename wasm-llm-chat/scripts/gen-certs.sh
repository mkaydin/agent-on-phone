#!/usr/bin/env bash
# Generate a local CA + HTTPS server certificate for LAN access (needed for WebGPU on iPhone/iPad).
# Re-run whenever the PC's LAN IP changes. The CA persists, so the iPhone only trusts it once.
#   --new-ca   also regenerate the CA (you must re-install/re-trust ca.mobileconfig on the iPhone)
set -euo pipefail
ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
CERT_DIR="$ROOT/certs"
WEB_CERT_DIR="$ROOT/web/certs"
mkdir -p "$CERT_DIR" "$WEB_CERT_DIR"

command -v openssl >/dev/null || { echo "openssl not found"; exit 1; }

# Collect IPv4 addresses of this PC's interfaces + loopback.
mapfile -t IPS < <(ip -4 -o addr show scope global 2>/dev/null | awk '{split($4,a,"/"); print a[1]}' | sort -u)
if [ "${#IPS[@]}" -eq 0 ]; then
  echo "⚠ No non-loopback IPv4 address found; the certificate will only cover localhost."
fi

# 1) Local root CA (persist across re-runs so the iPhone keeps trusting it)
if [ "${1:-}" = "--new-ca" ] || [ ! -f "$CERT_DIR/ca.key" ] || [ ! -f "$CERT_DIR/ca.crt" ]; then
  echo "==> creating local root CA"
  openssl req -x509 -newkey rsa:2048 -sha256 -nodes -days 3650 \
    -keyout "$CERT_DIR/ca.key" -out "$CERT_DIR/ca.crt" \
    -subj "/CN=Local LLM Chat Root CA/O=wasm-llm-chat" \
    -addext "basicConstraints=critical,CA:TRUE" \
    -addext "keyUsage=critical,keyCertSign,cRLSign" \
    -addext "subjectKeyIdentifier=hash" 2>/dev/null
  chmod 600 "$CERT_DIR/ca.key"
else
  echo "==> keeping existing root CA ($CERT_DIR/ca.crt)"
fi

# 2) Server certificate signed by the CA, with all current IPs as SANs (Apple requires SAN + <=825 days)
echo "==> creating server certificate for: localhost, 127.0.0.1${IPS[*]:+, ${IPS[*]}}"
openssl req -newkey rsa:2048 -sha256 -nodes \
  -keyout "$CERT_DIR/server.key" -out "$CERT_DIR/server.csr" \
  -subj "/CN=wasm-llm-chat local server/O=wasm-llm-chat" 2>/dev/null
{
  echo "authorityKeyIdentifier=keyid,issuer"
  echo "basicConstraints=CA:FALSE"
  echo "keyUsage=digitalSignature,keyEncipherment"
  echo "extendedKeyUsage=serverAuth"
  echo "subjectAltName=@alt_names"
  echo "[alt_names]"
  echo "DNS.1=localhost"
  echo "IP.1=127.0.0.1"
  idx=2
  for ip in "${IPS[@]}"; do
    echo "IP.$idx=$ip"
    idx=$((idx + 1))
  done
} > "$CERT_DIR/server-ext.cnf"
openssl x509 -req -in "$CERT_DIR/server.csr" -CA "$CERT_DIR/ca.crt" -CAkey "$CERT_DIR/ca.key" \
  -CAcreateserial -out "$CERT_DIR/server.crt" -days 800 -sha256 \
  -extfile "$CERT_DIR/server-ext.cnf" 2>/dev/null
chmod 600 "$CERT_DIR/server.key"
rm -f "$CERT_DIR/server.csr" "$CERT_DIR/server-ext.cnf"

# 3) Public CA files for devices: ca.crt (PEM) + ca.mobileconfig (iOS profile)
cp "$CERT_DIR/ca.crt" "$WEB_CERT_DIR/ca.crt"
openssl x509 -in "$CERT_DIR/ca.crt" -outform der -out "$CERT_DIR/ca.der"
python3 - "$CERT_DIR/ca.der" "$WEB_CERT_DIR/ca.mobileconfig" <<'PY'
import plistlib, sys, uuid
der = open(sys.argv[1], "rb").read()
profile = {
    "PayloadContent": [{
        "PayloadCertificateFileName": "ca.crt",
        "PayloadContent": der,
        "PayloadDescription": "Adds the local LLM Chat root certificate so Safari trusts the PC's HTTPS server.",
        "PayloadDisplayName": "Local LLM Chat Root CA",
        "PayloadIdentifier": "local.wasm-llm-chat.ca",
        "PayloadType": "com.apple.security.root",
        "PayloadUUID": str(uuid.uuid4()).upper(),
        "PayloadVersion": 1,
    }],
    "PayloadDescription": "Trust the local HTTPS certificate used by the wasm-llm-chat server on your LAN.",
    "PayloadDisplayName": "Local LLM Chat Root CA",
    "PayloadIdentifier": "local.wasm-llm-chat.profile",
    "PayloadOrganization": "wasm-llm-chat",
    "PayloadRemovalDisallowed": False,
    "PayloadType": "Configuration",
    "PayloadUUID": str(uuid.uuid4()).upper(),
    "PayloadVersion": 1,
}
with open(sys.argv[2], "wb") as f:
    plistlib.dump(profile, f, fmt=plistlib.FMT_XML)
PY
rm -f "$CERT_DIR/ca.der"

echo "==> done"
echo "    CA certificate : $CERT_DIR/ca.crt (iPhone profile: web/certs/ca.mobileconfig)"
echo "    Server cert/key: $CERT_DIR/server.crt / server.key (800 days, SANs: localhost + ${#IPS[@]} LAN IP(s))"
echo "    LAN HTTPS URLs :"
for ip in "${IPS[@]}"; do echo "      https://$ip:8443"; done
