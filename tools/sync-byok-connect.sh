#!/bin/sh
# Copy the byok-connect package (packages/byok-connect/src) to where the page loads it
# (static/agent/byok-connect). tests/byok-connect.test.mjs fails when the two differ.
set -eu
cd "$(dirname "$0")/.."
rm -f static/agent/byok-connect/*.js
cp packages/byok-connect/src/*.js static/agent/byok-connect/
echo "Copied $(ls packages/byok-connect/src/*.js | wc -l) files to static/agent/byok-connect/"
