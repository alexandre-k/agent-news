#!/bin/sh
# Copy the connect-llm-provider package (packages/connect-llm-provider/src) to where the page loads it
# (static/agent/connect-llm-provider). tests/connect-llm-provider.test.mjs fails when the two differ.
set -eu
cd "$(dirname "$0")/.."
rm -f static/agent/connect-llm-provider/*.js
cp packages/connect-llm-provider/src/*.js static/agent/connect-llm-provider/
echo "Copied $(ls packages/connect-llm-provider/src/*.js | wc -l) files to static/agent/connect-llm-provider/"
