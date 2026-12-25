#!/usr/bin/env bash
set -euo pipefail

# The default gateway in Vesta front-door mode, which turns on the family UI.
# family-front-door.js adds the secret and owner headers in front of it.

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../../../.." && pwd)"
NAME="family${MOLTIS_E2E_SPEECH_PORT:+-voice}${MOLTIS_E2E_FAMILY_INSTANCE:-}"
SECRET_FILE="${REPO_ROOT}/target/e2e-${NAME}.secret"

mkdir -p "${REPO_ROOT}/target"
printf '%s' "${MOLTIS_E2E_FAMILY_SECRET}" > "${SECRET_FILE}"

CONFIG_TOML="${REPO_ROOT}/target/e2e-${NAME}.toml"
cat > "${CONFIG_TOML}" <<'EOF'
[family]
intro = "I'm Vesta, the family assistant. I run at home."
suggestions = ["Photos from last Christmas", "Remember that Lea is allergic to nuts", "My beach photos", "A fourth one"]
vesta_version = "0.1.0"
atrium_url = "https://atrium.example.org/"

[[family.apps]]
id = "visum"
name = "Visum"
url = "https://visum.example.org"

[[family.apps]]
id = "garum"
name = "Recipes"
also = "Garum"
icon = "soup"
url = "https://garum.example.org"

[[family.apps]]
id = "evil"
name = "Evil"
url = "javascript:alert(1)"

[[family.services]]
label = "Remember what you tell me"
glyph = "bookmark"
description = "Only when you say so."

[[family.services]]
mcp = "odeum"
label = "Music"
glyph = "odeum"
description = "Coming with Odeum."

[[family.providers]]
name = "custom-splash"
label = "Flamma"

[[family.providers]]
name = "custom-macbook"
label = "the MacBook"
EOF
# Vesta itself, on the origin the browser is at.
cat >> "${CONFIG_TOML}" <<EOF

[[family.apps]]
id = "vesta"
name = "Vesta"
also = "Assistant"
url = "http://127.0.0.1:${MOLTIS_E2E_FAMILY_PORT}/"
EOF
# family-voice.spec.js serves the model and the speech on this port.
if [ -n "${MOLTIS_E2E_SPEECH_PORT:-}" ]; then
	cat >> "${CONFIG_TOML}" <<EOF

[providers]
offered = ["custom-voice"]

[providers.custom-voice]
base_url = "http://127.0.0.1:${MOLTIS_E2E_SPEECH_PORT}/v1"
api_key = "e2e"
models = ["e2e-voice"]

[chat]
date_calendar = true

[voice.stt]
provider = "whisper-local"

[voice.stt.whisper_local]
endpoint = "http://127.0.0.1:${MOLTIS_E2E_SPEECH_PORT}"

[voice.tts]
provider = "openai"

[voice.tts.openai]
base_url = "http://127.0.0.1:${MOLTIS_E2E_SPEECH_PORT}/v1"
EOF
fi
# family-provider.spec.js and family-private.spec.js answer as the second machine on this port.
if [ -n "${MOLTIS_E2E_FAMILY_HELPER_PORT:-}" ]; then
	cat >> "${CONFIG_TOML}" <<EOF

[providers]
offered = ["custom-splash", "custom-macbook"]

[providers.custom-splash]
base_url = "http://127.0.0.1:9/v1"
api_key = "e2e"
models = ["small"]
fetch_models = false

[providers.custom-macbook]
base_url = "http://127.0.0.1:${MOLTIS_E2E_FAMILY_HELPER_PORT}/v1"
api_key = "e2e"
models = ["big"]
fetch_models = false
reasoning_switch = true

[chat]
priority_models = ["small"]

[failover]
exact_model = true

[mcp.servers.sanitas]
command = "node"
args = ["${SCRIPT_DIR}/private-mcp-server.js"]
EOF
	# The other machine stands for a provider that may not receive private data.
	export MOLTIS_PRIVATE_PROVIDERS="custom-macbook"
fi
export MOLTIS_E2E_CONFIG_TOML="${CONFIG_TOML}"
export MOLTIS_E2E_RUNTIME_DIR="${REPO_ROOT}/target/e2e-runtime-${NAME}"
export MOLTIS_FRONT_DOOR_OWNER="${MOLTIS_E2E_FAMILY_OWNER}"
export MOLTIS_FRONT_DOOR_SECRET_FILE="${SECRET_FILE}"

# An empty home: the real one holds logins of cloud providers, which the gateway would use.
export RUSTUP_HOME="${RUSTUP_HOME:-${HOME}/.rustup}"
export CARGO_HOME="${CARGO_HOME:-${HOME}/.cargo}"
export HOME="${REPO_ROOT}/target/e2e-home-${NAME}"
rm -rf "${HOME}"
mkdir -p "${HOME}"
unset XDG_CONFIG_HOME XDG_DATA_HOME OPENAI_API_KEY ANTHROPIC_API_KEY GEMINI_API_KEY
exec node "${SCRIPT_DIR}/family-front-door.js"
