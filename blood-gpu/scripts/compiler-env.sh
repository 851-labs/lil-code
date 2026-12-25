# Sourced by b and hot.sh with $root set: where the pinned compiler keeps its files, away from ~/.blood.
# Its cache has to be outside the checkout. All worktrees share it: each gets a store of its own by its path, and
# the compiled objects are common to all and trimmed to 10 GB.
export BLOOD_CACHE_DIR="${BLOOD_CACHE_DIR:-$HOME/Library/Caches/miso-blood}"
export HOME="$(cd "$root/.toolchain" && pwd -P)/home" BLOOD_TOOLCHAIN=local
# Blood never removes the store of a deleted worktree, which is about a gigabyte.
for origin in "$BLOOD_CACHE_DIR"/v1/ws/*/origin; do
    [ -f "$origin" ] || continue
    checkout=$(sed -n 's/.*"physical_path":"\([^"]*\)".*/\1/p' "$origin")
    if [ -n "$checkout" ] && [ ! -e "$checkout" ]; then rm -rf "$(dirname "$origin")"; fi
done
