#!/bin/sh
# Turns the repository that flatpak-builder exported into a web site that
# Flatpak can install and update Kite from, and makes a bundle that remembers
# where it came from.
#
#   flatpak/make-site.sh REPO SITE URL [BRANCH]
#
# REPO    the exported repository (flatpak-builder --repo)
# SITE    directory to create; to be served at URL
# URL     where SITE will be reachable, without a slash at the end
# BRANCH  branch of the application in REPO (default: stable)
#
# With the secret key of a GPG key in the environment variable
# GPG_PRIVATE_KEY, the repository is signed and the files for installing
# carry the public key, so that Flatpak verifies what it downloads. With
# REQUIRE_SIGNING=true as well, there is no going on without that key.

set -eu

repo=$1
site=$2
url=$3
branch=${4:-stable}
app=io.github.n4n0gh.kite
runtime_repo=https://dl.flathub.org/repo/flathub.flatpakrepo

# What users install and update from is signed, or not made: with REQUIRE_SIGNING=true
# (a release, or a build published by hand) a missing key ends this here. Without the
# key, this used to go on and publish a repository nobody could check, with no word of it.
if [ "${REQUIRE_SIGNING:-}" = true ] && [ -z "${GPG_PRIVATE_KEY:-}" ]; then
    echo "make-site.sh: no signing key (GPG_PRIVATE_KEY), and this build is to be published: stopping" >&2
    exit 1
fi

sign=
bundle_key=
key_line=
if [ -n "${GPG_PRIVATE_KEY:-}" ]; then
    GNUPGHOME=$(mktemp -d)
    export GNUPGHOME
    trap 'rm -rf "$GNUPGHOME"' EXIT
    printf '%s\n' "$GPG_PRIVATE_KEY" | gpg --batch --quiet --import
    key_id=$(gpg --batch --list-secret-keys --with-colons | awk -F: '$1 == "sec" { print $5; exit }')
    sign="--gpg-sign=$key_id --gpg-homedir=$GNUPGHOME"
    gpg --batch --export "$key_id" > "$GNUPGHOME/public.gpg"
    key_line="GPGKey=$(base64 -w 0 < "$GNUPGHOME/public.gpg")"
    bundle_key="--gpg-keys=$GNUPGHOME/public.gpg"
    # shellcheck disable=SC2086
    flatpak build-sign "$repo" "$app" "$branch" $sign
    # Translations and debug symbols are published as parts of their own,
    # and are refused by clients unless signed as well.
    for part in Locale Debug; do
        if ls "$repo/refs/heads/runtime/$app.$part"/*/"$branch" > /dev/null 2>&1; then
            # shellcheck disable=SC2086
            flatpak build-sign --runtime "$repo" "$app.$part" "$branch" $sign
        fi
    done
    # The description that software centres show is a branch too. Dropping
    # it makes the next step write it anew, signed.
    rm -rf "$repo/refs/heads/appstream" "$repo/refs/heads/appstream2"
fi

# The summary is what clients read to learn what the repository offers.
# shellcheck disable=SC2086
flatpak build-update-repo --title=Kite --default-branch="$branch" --prune $sign "$repo"

rm -rf "$site"
mkdir -p "$site"
cp -a "$repo" "$site/repo"

# Installs Kite and adds the repository, for updates. With a name suggested for
# the repository, Flatpak keeps it as a remote of its own ("kite") that software
# centres read the catalogue of: Kite's icon, the version an update brings and
# what changed in it. Without, it becomes "kite-origin", marked as not to be
# listed, and Discover shows a box, "1.0.4 -> stable" and no notes.
cat > "$site/kite.flatpakref" <<REF
[Flatpak Ref]
Name=$app
Branch=$branch
Title=Kite
SuggestRemoteName=kite
Url=$url/repo/
RuntimeRepo=$runtime_repo
IsRuntime=false
$key_line
REF

# Adds the repository only.
cat > "$site/kite.flatpakrepo" <<REPO
[Flatpak Repo]
Title=Kite
Url=$url/repo/
Homepage=https://github.com/n4n0GH/Kite
Comment=KDE web browser with Firefox extension support
DefaultBranch=$branch
$key_line
REPO

cat > "$site/index.html" <<HTML
<!doctype html>
<html lang="en">
<meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>Kite for Flatpak</title>
<style>
  body { font: 1rem/1.5 system-ui, sans-serif; max-width: 40rem; margin: 3rem auto; padding: 0 1rem; }
  code { background: #8882; padding: .1em .3em; border-radius: .2em; }
</style>
<h1>Kite</h1>
<p>A KDE web browser written in Rust, with native support for Firefox extensions.</p>
<p><a href="kite.flatpakref">Install Kite</a> with Discover or another software centre, or from a terminal:</p>
<p><code>flatpak install --user $url/kite.flatpakref</code></p>
<p>Installed this way, Kite is kept up to date together with your other applications.</p>
<p><a href="https://github.com/n4n0GH/Kite">Source code and more about Kite</a></p>
</html>
HTML

# A single file for those who prefer a download; it updates from the same place.
# shellcheck disable=SC2086
flatpak build-bundle --repo-url="$url/repo/" --runtime-repo="$runtime_repo" $bundle_key "$repo" kite.flatpak "$app" "$branch"

echo "Site for $url written to $site"
