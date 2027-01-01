#!/usr/bin/env bash
# The stable workflow hands off only the three reviewed files. Never source a
# PKGBUILD or run makepkg on the runner holding the AUR private key.
set -euo pipefail

fail() {
  printf 'AUR publication failed: %s\n' "$*" >&2
  exit 1
}

field() {
  awk -v key="$1" '$1 == key && $2 == "=" { print $3 }' "$2"
}

files=(PKGBUILD .SRCINFO LICENSE)
[[ "${VERSION:-}" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || fail 'Expected a stable X.Y.Z version.'
for file in "${files[@]}"; do
  [[ -f recipe/$file && -s recipe/$file && ! -L recipe/$file ]] || fail "Invalid recipe/$file."
done
[[ "$(field pkgbase recipe/.SRCINFO)" == tterm-bin &&
   "$(field pkgname recipe/.SRCINFO)" == tterm-bin &&
   "$(field pkgver recipe/.SRCINFO)" == "$VERSION" &&
   "$(field pkgrel recipe/.SRCINFO)" == 1 &&
   -z "$(field epoch recipe/.SRCINFO)" ]] || fail "Expected tterm-bin $VERSION-1 in .SRCINFO."

: "${AUR_SSH_PRIVATE_KEY:?}" "${AUR_KNOWN_HOSTS:?}" "${AUR_GIT_NAME:?}" "${AUR_GIT_EMAIL:?}"
umask 077
export AUR_TEMP
AUR_TEMP=$(mktemp -d "${RUNNER_TEMP:?}/aur.XXXXXXXX")
trap 'rm -f "$AUR_TEMP/key" "$AUR_TEMP/known_hosts"; rmdir "$AUR_TEMP"' EXIT
printf '%s\n' "$AUR_SSH_PRIVATE_KEY" | tr -d '\r' > "$AUR_TEMP/key"
unset AUR_SSH_PRIVATE_KEY
printf '%s\n' "$AUR_KNOWN_HOSTS" > "$AUR_TEMP/known_hosts"
export GIT_SSH_COMMAND='ssh -F /dev/null -i "$AUR_TEMP/key" -o IdentitiesOnly=yes -o BatchMode=yes -o StrictHostKeyChecking=yes -o UserKnownHostsFile="$AUR_TEMP/known_hosts"'

# A new AUR repository has no commits. An existing one may already have a
# newer release, or a maintainer's higher pkgrel for this version.
git -c init.defaultBranch=master clone ssh://aur@aur.archlinux.org/tterm-bin.git aur
if git -C aur rev-parse --verify HEAD >/dev/null 2>&1; then
  [[ -f aur/.SRCINFO && ! -L aur/.SRCINFO &&
     "$(field pkgbase aur/.SRCINFO)" == tterm-bin &&
     "$(field pkgname aur/.SRCINFO)" == tterm-bin &&
     -z "$(field epoch aur/.SRCINFO)" ]] || fail 'Review the existing AUR package metadata.'
  old=$(field pkgver aur/.SRCINFO)
  rel=$(field pkgrel aur/.SRCINFO)
  [[ -n "$old" && -n "$rel" ]] || fail 'Existing AUR version or release is missing.'
  comparison=$(vercmp "$VERSION-1" "$old-$rel")
  case "$comparison" in
    -1) echo "AUR already has a newer version ($old-$rel)."; exit 0 ;;
    0)
      cmp -s recipe/.SRCINFO aur/.SRCINFO ||
        fail "Metadata changed for $VERSION-1. Review the checksums and pkgrel before publishing."
      echo "AUR already has tterm-bin $VERSION-1."
      exit 0
      ;;
    1) ;;
    *) fail 'Unexpected vercmp result.' ;;
  esac
fi

for file in "${files[@]}"; do
  [[ ! -L aur/$file && ! -d aur/$file ]] || fail "Unexpected path in the AUR repository: $file."
  install -m644 "recipe/$file" "aur/$file"
done
git -C aur add -- "${files[@]}"
git -C aur -c user.name="$AUR_GIT_NAME" -c user.email="$AUR_GIT_EMAIL" \
  commit -m ":package: Update tterm-bin to $VERSION for the stable release"
git -C aur push origin HEAD:master
