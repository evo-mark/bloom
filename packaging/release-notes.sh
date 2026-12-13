#!/usr/bin/env sh
# Release notes for a tag, in Markdown: every commit since the previous
# release (newest first) as a list item, its subject with the version-bump
# words (#patch, #minor, #major, #none) taken out and any further lines of
# its message indented beneath, then a link to the full comparison.
#
#   packaging/release-notes.sh <tag> [owner/repo]
#
# Needs the history and tags (a full clone: fetch-depth 0 in Actions).
set -eu

tag=${1:?usage: release-notes.sh <tag> [owner/repo]}
repo=${2:-${GITHUB_REPOSITORY:-evo-mark/bloom}}

# The release before this one (none for the first).
prev=$(git describe --tags --abbrev=0 --match 'v[0-9]*' "$tag^" 2>/dev/null || true)
range=${prev:+$prev..}$tag

strip_bumps() {
    sed -E 's/[[:space:]]*#(patch|minor|major|none)\b//Ig; s/[[:space:]]+$//'
}

for commit in $(git log --no-merges --format=%H "$range"); do
    subject=$(git log -1 --format=%s "$commit" | strip_bumps)
    [ -n "$subject" ] || continue
    printf -- '- %s\n' "$subject"
    # The rest of the message, without trailers (Co-Authored-By: …), blank
    # lines at either end, or bump words; indented to stay in the item.
    git log -1 --format=%b "$commit" \
        | grep -viE '^(co-authored-by|signed-off-by|reviewed-by|reported-by):' \
        | strip_bumps \
        | awk 'NF { if (!seen) print ""; for (; blanks > 0; blanks--) print ""; print "  " $0; seen = 1; next }
               seen { blanks++ }'
done

echo
if [ -n "$prev" ]; then
    echo "**Full Changelog**: https://github.com/$repo/compare/$prev...$tag"
else
    echo "**Full Changelog**: https://github.com/$repo/commits/$tag"
fi
