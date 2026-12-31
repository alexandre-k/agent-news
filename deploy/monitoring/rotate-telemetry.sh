#!/usr/bin/env bash
# Rotate and prune telemetry/log storage so total usage never crosses 100 GiB
# (hard cap for hosts with 600 GiB free remaining), with per-namespace visibility
# and quota enforcement.
#
# Usage:
#   ./rotate-telemetry.sh [OPTIONS]
#
# Options:
#   --root DIR                  Base directory holding namespace subdirs or component dirs (default: /var/lib/monitoring)
#   --max-gib N                 Hard cap in GiB (default: 100)
#   --warn-gib N                Soft warning/compress threshold in GiB (default: 75)
#   --target-gib N              Prune down to this watermark in GiB when over hard threshold (default: 70)
#   --hard-gib N                Trigger pruning at this GiB (default: 90, strictly below max-gib)
#   --namespace-quota NS=GIB    Per-namespace quota (repeatable, e.g. --namespace-quota agent-news=40)
#   --metrics-file PATH         Optional Prometheus node_exporter textfile output path
#   --dry-run                   Print what would be rotated/deleted without touching files
#   -h, --help                  Show this help

set -euo pipefail

ROOT="/var/lib/monitoring"
MAX_GIB=100
WARN_GIB=75
HARD_GIB=90
TARGET_GIB=70
METRICS_FILE=""
DRY_RUN=0
declare -A NS_QUOTA=()

while [[ $# -gt 0 ]]; do
  case "$1" in
    --root) ROOT="$2"; shift 2 ;;
    --max-gib) MAX_GIB="$2"; shift 2 ;;
    --warn-gib) WARN_GIB="$2"; shift 2 ;;
    --hard-gib) HARD_GIB="$2"; shift 2 ;;
    --target-gib) TARGET_GIB="$2"; shift 2 ;;
    --namespace-quota)
      kv="$2"
      ns="${kv%%=*}"
      q="${kv#*=}"
      NS_QUOTA["$ns"]="$q"
      shift 2
      ;;
    --metrics-file) METRICS_FILE="$2"; shift 2 ;;
    --dry-run) DRY_RUN=1; shift ;;
    -h|--help)
      sed -n '2,20p' "$0" | sed 's/^# \{0,1\}//'
      exit 0
      ;;
    *) echo "unknown option: $1" >&2; exit 2 ;;
  esac
done

GIB=$((1024 * 1024 * 1024))
MAX_BYTES=$((MAX_GIB * GIB))
WARN_BYTES=$((WARN_GIB * GIB))
HARD_BYTES=$((HARD_GIB * GIB))
TARGET_BYTES=$((TARGET_GIB * GIB))

if [[ ! -d "$ROOT" ]]; then
  echo "ERROR: root directory does not exist: $ROOT" >&2
  exit 1
fi

dir_bytes() {
  local p="$1"
  if [[ -d "$p" ]]; then
    du -sb "$p" 2>/dev/null | awk '{print $1}'
  else
    echo 0
  fi
}

format_gib() {
  awk -v b="$1" 'BEGIN { printf "%.2f", b / 1073741824 }'
}

# Measure per-namespace directories under ROOT (e.g. ROOT/<namespace>/...)
declare -A NS_BYTES=()
TOTAL_BYTES=0
while IFS= read -r -d '' d; do
  ns="$(basename "$d")"
  b="$(dir_bytes "$d")"
  NS_BYTES["$ns"]="$b"
  TOTAL_BYTES=$((TOTAL_BYTES + b))
done < <(find "$ROOT" -mindepth 1 -maxdepth 1 -type d -print0 | sort -z)

# Account for top-level files directly under ROOT under "unlabelled"
TOP_BYTES=0
while IFS= read -r -d '' f; do
  sz="$(stat -c %s "$f" 2>/dev/null || echo 0)"
  TOP_BYTES=$((TOP_BYTES + sz))
done < <(find "$ROOT" -mindepth 1 -maxdepth 1 -type f -print0)
if (( TOP_BYTES > 0 )); then
  NS_BYTES["unlabelled"]="$TOP_BYTES"
  TOTAL_BYTES=$((TOTAL_BYTES + TOP_BYTES))
fi

echo "INFO: telemetry root=$ROOT total=$(format_gib "$TOTAL_BYTES")GiB (warn=${WARN_GIB}GiB hard=${HARD_GIB}GiB max=${MAX_GIB}GiB target=${TARGET_GIB}GiB dry_run=${DRY_RUN})"
for ns in "${!NS_BYTES[@]}"; do
  q="${NS_QUOTA[$ns]:-unset}"
  echo "INFO:   namespace=${ns} bytes=${NS_BYTES[$ns]} ($(format_gib "${NS_BYTES[$ns]}")GiB) quota=${q}GiB"
done

PRUNED_BYTES=0
PRUNED_FILES=0

# Soft threshold: compress uncompressed rotated .log / .jsonl files older than 1 day
if (( TOTAL_BYTES >= WARN_BYTES )); then
  echo "WARN: total usage $(format_gib "$TOTAL_BYTES")GiB >= warn threshold ${WARN_GIB}GiB; compressing old logs"
  while IFS= read -r -d '' f; do
    if (( DRY_RUN == 1 )); then
      echo "DRY-RUN: gzip $f"
    else
      gzip -f "$f" 2>/dev/null || true
    fi
  done < <(find "$ROOT" -type f \( -name '*.log' -o -name '*.jsonl' \) -mtime +0 -print0)
fi

# Hard threshold: prune oldest files from namespaces over quota first, then globally until <= TARGET_BYTES
prune_dir_oldest() {
  local dir="$1"
  local goal_bytes="$2"
  local cur_bytes
  cur_bytes="$(dir_bytes "$dir")"
  while (( TOTAL_BYTES > goal_bytes && cur_bytes > 0 )); do
    local oldest
    oldest="$(find "$dir" -type f -printf '%T@ %s %p\n' 2>/dev/null | sort -n | head -n 1 || true)"
    [[ -z "$oldest" ]] && break
    local sz path
    sz="$(awk '{print $2}' <<<"$oldest")"
    path="$(cut -d' ' -f3- <<<"$oldest")"
    if (( DRY_RUN == 1 )); then
      echo "DRY-RUN: delete $path ($(format_gib "$sz")GiB)"
      # Break after reporting in dry-run to avoid infinite loop
      break
    else
      rm -f "$path"
      echo "PRUNED: $path (${sz} bytes)"
    fi
    TOTAL_BYTES=$((TOTAL_BYTES - sz))
    cur_bytes=$((cur_bytes - sz))
    PRUNED_BYTES=$((PRUNED_BYTES + sz))
    PRUNED_FILES=$((PRUNED_FILES + 1))
  done
}

# 1. Enforce per-namespace quotas if usage exceeds quota
for ns in "${!NS_QUOTA[@]}"; do
  if [[ "$ns" == "unlabelled" ]]; then
    continue
  fi
  q_bytes=$((NS_QUOTA["$ns"] * GIB))
  cur="${NS_BYTES[$ns]:-0}"
  if (( cur > q_bytes )); then
    echo "WARN: namespace=$ns over quota ($(format_gib "$cur")GiB > ${NS_QUOTA[$ns]}GiB)"
    ns_dir="$ROOT/$ns"
    if (( DRY_RUN == 1 )); then
      echo "DRY-RUN: would prune oldest files in $ns_dir down to ${NS_QUOTA[$ns]}GiB"
    else
      while (( cur > q_bytes )); do
        oldest="$(find "$ns_dir" -type f -printf '%T@ %s %p\n' 2>/dev/null | sort -n | head -n 1 || true)"
        [[ -z "$oldest" ]] && break
        sz="$(awk '{print $2}' <<<"$oldest")"
        path="$(cut -d' ' -f3- <<<"$oldest")"
        rm -f "$path"
        echo "PRUNED(quota): $path (${sz} bytes)"
        cur=$((cur - sz))
        TOTAL_BYTES=$((TOTAL_BYTES - sz))
        PRUNED_BYTES=$((PRUNED_BYTES + sz))
        PRUNED_FILES=$((PRUNED_FILES + 1))
      done
    fi
    NS_BYTES["$ns"]="$cur"
  fi
done

# 2. Enforce global hard threshold before 100 GiB
if (( TOTAL_BYTES >= HARD_BYTES )); then
  echo "ERROR: total usage $(format_gib "$TOTAL_BYTES")GiB >= hard threshold ${HARD_GIB}GiB (max ${MAX_GIB}GiB); pruning to ${TARGET_GIB}GiB"
  # Sort namespaces largest-first
  while read -r _ ns; do
    (( TOTAL_BYTES <= TARGET_BYTES )) && break
    [[ "$ns" == "unlabelled" ]] && continue
    prune_dir_oldest "$ROOT/$ns" "$TARGET_BYTES"
  done < <(
    for ns in "${!NS_BYTES[@]}"; do
      printf '%s %s\n' "${NS_BYTES[$ns]}" "$ns"
    done | sort -rn
  )
fi

if [[ -n "$METRICS_FILE" ]]; then
  tmp="${METRICS_FILE}.tmp"
  {
    echo "# HELP telemetry_storage_bytes Disk usage of telemetry/log storage by namespace."
    echo "# TYPE telemetry_storage_bytes gauge"
    for ns in "${!NS_BYTES[@]}"; do
      echo "telemetry_storage_bytes{namespace=\"${ns}\"} ${NS_BYTES[$ns]}"
    done
    echo "# HELP telemetry_storage_cap_bytes Hard total cap for telemetry/log storage (100 GiB)."
    echo "# TYPE telemetry_storage_cap_bytes gauge"
    echo "telemetry_storage_cap_bytes ${MAX_BYTES}"
    echo "# HELP telemetry_pruned_bytes_last_run Bytes deleted during the last rotation run."
    echo "# TYPE telemetry_pruned_bytes_last_run gauge"
    echo "telemetry_pruned_bytes_last_run ${PRUNED_BYTES}"
    echo "# HELP telemetry_pruned_files_last_run Files deleted during the last rotation run."
    echo "# TYPE telemetry_pruned_files_last_run gauge"
    echo "telemetry_pruned_files_last_run ${PRUNED_FILES}"
  } > "$tmp"
  mv "$tmp" "$METRICS_FILE"
fi

echo "INFO: done pruned_files=${PRUNED_FILES} pruned_bytes=${PRUNED_BYTES} final_total=$(format_gib "$TOTAL_BYTES")GiB"
