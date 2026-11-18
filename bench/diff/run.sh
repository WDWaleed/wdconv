#!/usr/bin/env bash
set -euo pipefail

# M00 Acceptance Gate script
SCRIPT_DIR="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
ROOT_DIR="$(cd "${SCRIPT_DIR}/../.." && pwd)"

EXPECT_FILE="${1:-${SCRIPT_DIR}/baseline.json}"
BINARY="${2:-${ROOT_DIR}/target/release/wdconv}"

echo "Running M00 differential gate against: ${EXPECT_FILE}"
python3 -u "${SCRIPT_DIR}/runner.py" --binary "${BINARY}" --expect "${EXPECT_FILE}"
