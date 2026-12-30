#!/bin/bash
# For the author, the first time only: puts this folder, and nothing else, on GitHub for everyone to see.
# It shows what it will publish and asks first. After that, `bash release.sh 3.7.0` releases a version.
set -euo pipefail
cd "$(dirname "$0")"
here="$(pwd -P)"
repo="milad1372/pspsps"
stop() { echo "$*" >&2; echo "Nothing was published." >&2; exit 1; }

grep -q '^name = "pspsps"' Cargo.toml 2>/dev/null || stop "This is not the Pspsps folder: $here"
command -v gh >/dev/null || stop "This needs gh, GitHub's own command: brew install gh"
gh auth status >/dev/null 2>&1 || stop "Sign in to GitHub first: gh auth login"
if gh repo view "$repo" >/dev/null 2>&1; then
    stop "GitHub already has $repo. Delete that one first, at https://github.com/$repo/settings"
fi

grep -v ' ' assets/update.pub | grep -q . || bash release.sh key || stop "There is no key yet."
[ -e .git ] || git init --quiet
[ "$(git rev-parse --show-toplevel)" = "$here" ] || stop "Git would take more than this folder: $(git rev-parse --show-toplevel)"
git symbolic-ref HEAD refs/heads/main
git add --all
files="$(git ls-files | wc -l | tr -d ' ')"
size="$(git ls-files -z | xargs -0 cat | wc -c | tr -d ' ')"
echo
git ls-files | sed 's/^/  /'
echo
echo "$files files, $((size / 1000)) kB, from $here"
[ "$files" -le 90 ] && [ "$size" -le 3000000 ] || stop "That is more than Pspsps has, so something else is in this folder."
read -r -p "Put exactly these files on GitHub, for everyone to see? [y/N] " answer
[ "$answer" = "y" ] || [ "$answer" = "Y" ] || stop "All right."
git diff --cached --quiet 2>/dev/null || git commit --quiet -m "Pspsps"
gh repo create "$repo" --public --source . --push
echo "Done. To release the first version: bash $here/release.sh $(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
