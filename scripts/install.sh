#!/bin/sh
# Install the official prebuilt Linux CLI in a user-writable directory.
set -eu
repo=Drexal-Labs/gondra
usage() { echo 'Usage: install.sh [--version vX.Y.Z] [--dir DIR]'; }
tag=''; bindir=${HOME:?}/.local/bin
while [ "$#" -gt 0 ]; do
  case "$1" in
    --version) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; tag=$2; shift 2 ;;
    --dir) [ "$#" -ge 2 ] || { usage >&2; exit 2; }; bindir=$2; shift 2 ;;
    -h|--help) usage; exit 0 ;;
    *) usage >&2; exit 2 ;;
  esac
done
[ "$(uname -s)" = Linux ] || { echo 'This installer is for Linux.' >&2; exit 1; }
case "$(uname -m)" in
  x86_64|amd64) target=x86_64-unknown-linux-gnu ;;
  aarch64|arm64) target=aarch64-unknown-linux-gnu ;;
  *) echo 'Unsupported Linux architecture.' >&2; exit 1 ;;
esac
command -v cosign >/dev/null || { echo 'Install Sigstore cosign 3 from your trusted package manager to verify the release.' >&2; exit 1; }
# gh supports authenticated downloads from private repositories. curl handles
# public releases using HTTPS even when the GitHub CLI is unavailable.
if [ -z "$tag" ]; then
  if command -v gh >/dev/null && gh auth status >/dev/null 2>&1; then
    tag=$(gh release view --repo "$repo" --json tagName --jq .tagName)
  else
    api=$(curl --proto '=https' --proto-redir '=https' -fsSL "https://api.github.com/repos/$repo/releases/latest")
    tag=$(printf '%s' "$api" | python3 -c 'import json,sys; print(json.load(sys.stdin)["tag_name"])')
  fi
fi
case "$tag" in v*) ;; *) tag=v$tag ;; esac
printf '%s\n' "$tag" | grep -Eq '^v[0-9]+\.[0-9]+\.[0-9]+([-+][A-Za-z0-9.+-]+)?$' || { echo 'Invalid release version.' >&2; exit 2; }
work=$(mktemp -d)
candidate=''
cleanup() { rm -rf "$work"; if [ -n "$candidate" ]; then rm -f "$candidate"; fi; }
trap cleanup EXIT
trap 'exit 1' HUP INT TERM
name=gondra-$tag-$target
if command -v gh >/dev/null && gh auth status >/dev/null 2>&1; then
  gh release download "$tag" --repo "$repo" --dir "$work" --pattern SHA256SUMS --pattern SHA256SUMS.sigstore.json --pattern "$name"
else
  for asset in SHA256SUMS SHA256SUMS.sigstore.json "$name"; do
    curl --proto '=https' --proto-redir '=https' -fsSL "https://github.com/$repo/releases/download/$tag/$asset" -o "$work/$asset"
  done
fi
cosign verify-blob --bundle "$work/SHA256SUMS.sigstore.json" --certificate-identity "https://github.com/$repo/.github/workflows/release.yml@refs/tags/$tag" --certificate-oidc-issuer https://token.actions.githubusercontent.com "$work/SHA256SUMS" >/dev/null
expected=$(awk -v name="$name" '$2==name {sum=$1; n++} END {if(n!=1) exit 1; print sum}' "$work/SHA256SUMS")
(cd "$work" && printf '%s  %s\n' "$expected" "$name" | sha256sum --check --status)
mkdir -p "$bindir"
candidate=$(mktemp "$bindir/.gondra-install.XXXXXXXX")
cp "$work/$name" "$candidate"
chmod 755 "$candidate"
[ "$(GONDRA_NO_UPDATE_NOTICES=1 "$candidate" --version)" = "gondra ${tag#v}" ] || { echo 'Release executable version mismatch.' >&2; exit 1; }
mv -f "$candidate" "$bindir/gondra"
candidate=''
printf 'Installed Gondra %s in %s\n' "${tag#v}" "$bindir"
