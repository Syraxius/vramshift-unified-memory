#!/usr/bin/env bash
# Restore the exact public text used by Experiment 54 without running old code.
# Invoke from the repository root. Redirect stdout to a new file outside Git.
set -euo pipefail
revision=156d41070f15c6dc4a3feec405a2ce7eb27c7e3e
git cat-file -e "$revision^{commit}" || {
    echo 'Fetch tag v0.1.0-alpha.6 for the public fixture.' >&2
    exit 1
}
printf 'Review the following three Python files as a performance engineer.\n'
for name in auto_servers.py auto_fanout.py auto_performance.py; do
    printf -- '--- %s ---\n' "$name"
    git cat-file blob "$revision:experiment/$name"
    printf '\n'
done
printf 'What could bias a comparison between sequential and concurrent requests? Point to one function and give one concrete improvement to the measurement. Answer in under 90 words.\nReview:\n'
