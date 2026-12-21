#!/usr/bin/env bash
set -euo pipefail

# The default gateway in Vesta front-door mode, which turns on the family UI.
# Specs send the secret and owner headers from playwright.config.cjs.

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../../../.." && pwd)"
SECRET_FILE="${REPO_ROOT}/target/e2e-family.secret"

mkdir -p "${REPO_ROOT}/target"
printf '%s' "${MOLTIS_E2E_FAMILY_SECRET}" > "${SECRET_FILE}"

CONFIG_TOML="${REPO_ROOT}/target/e2e-family.toml"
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
export MOLTIS_E2E_CONFIG_TOML="${CONFIG_TOML}"
export MOLTIS_E2E_PORT="${MOLTIS_E2E_FAMILY_PORT}"
export MOLTIS_E2E_RUNTIME_DIR="${REPO_ROOT}/target/e2e-runtime-family"
export MOLTIS_FRONT_DOOR_OWNER="${MOLTIS_E2E_FAMILY_OWNER}"
export MOLTIS_FRONT_DOOR_SECRET_FILE="${SECRET_FILE}"
exec "${SCRIPT_DIR}/start-gateway.sh"
