#!/bin/bash
# For the author of Pspsps.
#   bash release.sh key      makes the key that signs every version. Once, and before the first release.
#   bash release.sh 3.8.0    releases a version. Nobody sees it until you say yes at the end.
# It needs Rust, and GitHub's own command, gh. You can run it again if something fails on the way.
set -euo pipefail
cd "$(dirname "$0")"
export PATH="$PATH:$HOME/.cargo/bin"
public="assets/update.pub"
stop() { echo "$*" >&2; exit 1; }
tool() { cargo run --quiet --release --manifest-path release/Cargo.toml --target-dir target/release-tool -- "$@"; }
sure() { local answer; read -r -p "$1 [y/N] " answer; [ "$answer" = "y" ] || [ "$answer" = "Y" ]; }

if [ "${1:-}" = "key" ]; then
    tool key "$public"
    exit
fi
version="${1:-}"
[[ "$version" =~ ^[0-9]+\.[0-9]+\.[0-9]+$ ]] || stop "Which version? For example: bash release.sh 3.8.0"
tag="v$version"

command -v gh >/dev/null || stop "This needs gh, GitHub's own command. On a Mac: brew install gh. Then: gh auth login"
gh auth status >/dev/null 2>&1 || stop "Sign in to GitHub first: gh auth login"
grep -v ' ' "$public" | grep -q . || stop "Make your key first: bash release.sh key"
[ -z "$(git status --porcelain)" ] || stop "Some changes are not committed yet. Commit them first."

own="$(sed -n 's/^version = "\(.*\)"/\1/p' Cargo.toml | head -1)"
if [ "$own" != "$version" ]; then
    sure "Pspsps is at $own. Make it $version?" || stop "Nothing was changed."
    sed -i.old "s/^version = \"$own\"/version = \"$version\"/" Cargo.toml && rm Cargo.toml.old
    cargo update --quiet --package pspsps
    git commit --quiet -am "Pspsps $version"
fi

commit="$(git rev-parse HEAD)"
there="$(git ls-remote origin "refs/tags/$tag" | cut -f1)"
if [ -z "$there" ]; then
    git push --quiet origin HEAD
    git tag --force "$tag" "$commit" >/dev/null
    git push --quiet origin "refs/tags/$tag"
elif [ "$there" != "$commit" ]; then
    stop "GitHub already has $tag, made from something else than what is here."
fi

echo "GitHub builds Pspsps $version. This takes about ten minutes..."
run=""
for _ in $(seq 30); do
    run="$(gh run list --workflow release.yml --commit "$commit" --branch "$tag" --limit 1 --json databaseId --jq '.[0].databaseId // empty')"
    [ -n "$run" ] && break
    sleep 4
done
[ -n "$run" ] || stop "GitHub didn't start to build. Look at the Actions page of the project."
gh run watch "$run" --exit-status --interval 15 >/dev/null || stop "GitHub couldn't build it. To see why: gh run view $run --log-failed"

files="$(mktemp -d)"
trap 'rm -rf "$files"' EXIT
names=(Pspsps.exe Pspsps-mac.zip pspsps-linux-x86_64.tar.gz pspsps-linux-aarch64.tar.gz)
gh release download "$tag" --dir "$files" $(printf -- '--pattern %s ' "${names[@]}") || stop "The draft couldn't be downloaded."
paths=()
signatures=()
for name in "${names[@]}"; do
    [ -s "$files/$name" ] || stop "The draft on GitHub has no $name."
    paths+=("$files/$name")
    signatures+=("$files/$name.minisig")
done
# Try the one for this computer before anybody else gets it.
case "$(uname -s)-$(uname -m)" in
    Darwin-*) ditto -x -k "$files/Pspsps-mac.zip" "$files/try"; program="$files/try/Pspsps.app/Contents/MacOS/Pspsps" ;;
    Linux-*) mkdir "$files/try"; tar xzf "$files/pspsps-linux-$(uname -m).tar.gz" -C "$files/try"; program="$files/try/pspsps/pspsps" ;;
    *) program="" ;;
esac
if [ -n "$program" ]; then
    says="$("$program" version || true)"
    [ "$says" = "$version" ] || stop "The new program doesn't say that it is $version, but: $says"
fi

tool sign "$version" "$public" "${paths[@]}" || stop "Nothing was signed or published."
gh release upload "$tag" "${signatures[@]}" --clobber || stop "The signatures couldn't be uploaded. Run this again."
echo
echo "Everything is ready: $(gh release view "$tag" --json url --jq .url)"
if sure "Publish it now? Everyone who has Pspsps is then offered $version."; then
    gh release edit "$tag" --draft=false --latest >/dev/null || stop "GitHub didn't publish it. Run this again."
    echo "Pspsps $version is out."
else
    echo "It stays a draft that only you can see. Run this again when you want to publish it."
fi
