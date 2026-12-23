#!/bin/sh
# Prints what a changelog says about one version, and fails if it says
# nothing: sh scripts/changelog.sh <CHANGELOG.md> <version>
set -eu
[ -f "$1" ] || { echo "$1 is missing" >&2; exit 1; }
notes=$(tr -d '\r' <"$1" | awk -v v="$2" '/^## /{on=($2==v);next} on')
[ -n "$(printf %s "$notes" | tr -d '[:space:]')" ] || { echo "$1 has no \"## $2\" section" >&2; exit 1; }
printf '%s\n' "$notes" | sed '/./,$!d'
