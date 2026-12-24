#!/usr/bin/env bash
# conformance.sh: run the Open Agentic Web Challenge conformance check (Cognizant AI Labs,
# https://github.com/cognizant-ai-labs/agentic-web/tree/main/conformance) against Agent News.
#
#   ./conformance.sh                                  # the live site: files, page and the real request
#   ./conformance.sh --files-only                     # the live site's files only (always FAIL: see below)
#   ./conformance.sh http://localhost:8080/agent/ --local-site --show-browser
#   CONFORMANCE_OPENROUTER_API_KEY=... ./conformance.sh --json
#
# Every option of check_site.mjs passes through (--origin, --timeout, --json, --files-only,
# --scripted-only, --local-site, --show-browser, --chrome). This script adds two:
#   --yes        run the page check on a site that is not on this computer without asking.
#   --update     fetch the pinned check again (after AGENTIC_WEB_REF changes).
#   --fetch      only fetch the pinned check, and run nothing (the container image does this).
# With no URL, it checks https://news.packetwraith.site/agent/, the folder that holds
# agent-manifest.json.
#
# What the check needs: Node.js 22 or newer and, for the page check, Google Chrome or
# Chromium 120+ (not Ubuntu's snap Chromium); git or curl to fetch the check once.
# Keys for the one real model request come only from CONFORMANCE_* variables, such as
# CONFORMANCE_OPENROUTER_API_KEY; without one, that request is skipped and the rest runs.
#
# The page check opens the site in headless Chrome and calls its actions with made-up
# values, irreversible ones included; it blocks the writes it can see, not all. Point it
# at a local or test copy of the site when you can. --files-only skips the page check,
# so its result is always FAIL, even when every file passes: read the file lines.
#
# Exit codes are the check's: 0 PASS, 1 FAIL (also when it couldn't finish), 2 a bad
# argument or an error that stopped it.
set -euo pipefail

# The check, pinned to one commit of cognizant-ai-labs/agentic-web (Apache License 2.0).
AGENTIC_WEB_REPO="${AGENTIC_WEB_REPO:-https://github.com/cognizant-ai-labs/agentic-web}"
AGENTIC_WEB_REF="${AGENTIC_WEB_REF:-287d599e180256b79786e30e5a435ef6de88050e}"
DEFAULT_URL="https://news.packetwraith.site/agent/"

here="$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)"
cache="${CONFORMANCE_DIR:-$here/.conformance}"
src="$cache/agentic-web-$AGENTIC_WEB_REF"

say() { printf 'conformance.sh: %s\n' "$*" >&2; }
die() { say "$*"; exit 2; }

url=""
yes=0
update=0
fetch=0
files_only=0
args=()
while (($#)); do
  case "$1" in
    --yes) yes=1 ;;
    --update) update=1 ;;
    --fetch) fetch=1 ;;
    --files-only) files_only=1; args+=("$1") ;;
    --origin|--timeout|--chrome) args+=("$1" "${2:-}"); shift ;;
    --*) args+=("$1") ;;
    *) [[ -z "$url" ]] && url="$1" || die "one URL only (got '$url' and '$1')" ;;
  esac
  shift
done
url="${url:-$DEFAULT_URL}"

command -v node >/dev/null || die "Node.js 22 or newer is needed: https://nodejs.org/"
major="$(node -p 'process.versions.node.split(".")[0]')"
((major >= 22)) || die "Node.js 22 or newer is needed; this is $(node --version)."

# Fetch the pinned check once, and check that it is that commit.
if ((update)) || [[ ! -f "$src/conformance/check_site.mjs" ]]; then
  rm -rf "$src.tmp"
  mkdir -p "$cache"
  if command -v git >/dev/null; then
    say "fetching the check at ${AGENTIC_WEB_REF:0:12} from $AGENTIC_WEB_REPO"
    git init -q "$src.tmp"
    git -C "$src.tmp" fetch -q --depth 1 "$AGENTIC_WEB_REPO" "$AGENTIC_WEB_REF"
    git -C "$src.tmp" -c advice.detachedHead=false checkout -q FETCH_HEAD
    got="$(git -C "$src.tmp" rev-parse HEAD)"
    [[ "$got" == "$AGENTIC_WEB_REF" ]] || die "fetched $got, not the pinned $AGENTIC_WEB_REF"
  elif command -v curl >/dev/null; then
    say "fetching the check at ${AGENTIC_WEB_REF:0:12} (no git: the tarball of that commit)"
    mkdir -p "$src.tmp"
    curl -fsSL "$AGENTIC_WEB_REPO/archive/$AGENTIC_WEB_REF.tar.gz" | tar -xz -C "$src.tmp" --strip-components 1
  else
    die "git or curl is needed to fetch the check once"
  fi
  rm -rf "$src"
  mv "$src.tmp" "$src"
fi

# The check's files are ES modules with no package.json of their own, so Node would read
# the nearest one up the tree (this repo's) and warn that it names no module type. One
# in the cache folder says it, and changes nothing in the pinned check.
[[ -f "$cache/package.json" ]] || printf '{ "type": "module", "private": true }\n' > "$cache/package.json"

((fetch)) && { say "the check is in $src"; exit 0; }

# The page check runs the site's actions: ask before doing that to a site elsewhere.
host="$(node -e 'try { console.log(new URL(process.argv[1]).hostname) } catch { console.log("") }' "$url")"
case "$host" in localhost|127.0.0.1|\[::1\]|::1) local=1 ;; *) local=0 ;; esac
if ((!files_only && !local && !yes)); then
  say "the page check opens $url in Chrome and calls its actions with made-up values;"
  say "some writes can really happen. A test copy of the site is safer (see the top of this file)."
  if [[ -t 0 ]]; then
    read -r -p "Run the page check on $host? [y/N] " answer
    [[ "$answer" =~ ^[Yy] ]] || { say "stopped. Add --files-only for the files alone, or --yes to skip this question."; exit 2; }
  else
    die "not asked (no terminal): add --yes to run the page check, or --files-only."
  fi
fi

if ((files_only)); then
  say "--files-only: the page check is skipped, so the result line says FAIL even when the files pass."
fi

cd "$src"
exec node conformance/check_site.mjs "$url" ${args[@]+"${args[@]}"}
