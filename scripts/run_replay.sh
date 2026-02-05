#!/usr/bin/env bash
set -euo pipefail

REPLAY_FILE="${1:-replay/market.jsonl}"

cargo run -- --mode replay --run-seconds 60 --instrument spot --replay-file "${REPLAY_FILE}"
