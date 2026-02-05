#!/usr/bin/env bash
set -euo pipefail

cargo run -- --mode live --run-seconds 60 --instrument spot
