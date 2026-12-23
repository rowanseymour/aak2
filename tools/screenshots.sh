#!/bin/sh
# Rebuilds the README's screenshots in docs/screenshots/: those from the game
# each set up through its MCP by tools/screenshots.py, and the
# editor's with a window open on an object. Name some to rebuild only those. K2's, named k2-*, are
# shot from the folder K2_INSTALL names, and skipped without it.
#
#   tools/screenshots.sh "/path/to/Axis and Allies 2004" [name...]
#
# With --compare, shoots scenes several times each from this checkout and from
# a git ref, and says which differ by more than shots from one build differ
# among themselves: for checking that a change draws what it drew before. The
# scenes are the README's, but with those on this project's gallery map in
# place of its staged fights. The shots, and for each scene that differs an
# image of where, go in target/screenshots-compare/. TAKES sets how many shots
# each build takes of a scene (default 2); more catch rarer flickers. The ref's
# game has to take the driving requests the scenes use, and reads this
# checkout's data/.
#
#   tools/screenshots.sh --compare main "/path/to/Axis and Allies 2004" [name...]
#
# Needs ImageMagick 7 (`magick`).

set -eu

usage() {
    echo "usage: $0 [--compare <ref>] <game dir> [name...]" >&2
    exit 2
}

ref=
if [ "${1:-}" = --compare ]; then
    [ $# -ge 2 ] || usage
    ref=$2
    shift 2
fi
[ $# -ge 1 ] || usage
game=$1
shift
k2=${K2_INSTALL:-}
only=" $* "
root=$(cd "$(dirname "$0")/.." && pwd)
work=$(mktemp -d)
cleanup() {
    if [ -n "$ref" ] && [ -d "$work/base" ]; then
        git -C "$root" worktree remove --force "$work/base" || true
    fi
    rm -rf "$work"
}
trap cleanup EXIT
# Not every shell runs the EXIT trap when interrupted.
trap 'exit 130' INT TERM

# Scenes whose shot couldn't be taken, reported once they've all been tried.
failed=

# shoot <name> <command...>: runs the command that saves <name>'s frame,
# noting the scene as failed if it doesn't.
shoot() {
    name=$1
    shift
    if "$@"; then
        taken "$name"
    else
        failed="$failed $name"
    fi
}

W=1000
H=562

wanted() {
    [ "$only" = "  " ] || case $only in *" $1 "*) true ;; *) false ;; esac
}

# play <name>: the program and game folder a scene is shot from, as "$prog"
# and "$dir", or false for a K2 scene with no K2 to shoot it from.
play() {
    case $1 in
    k2-*)
        prog=$bin/k2 dir=$k2
        if [ -z "$k2" ]; then
            echo "skipping $1: K2_INSTALL isn't set" >&2
            return 1
        fi
        ;;
    *) prog=$bin/aa dir=$game ;;
    esac
}

# taken <name>: the scene's frame is in $work/<name>.png. For the README it's
# cropped into docs/screenshots/; when comparing it's kept as this take.
taken() {
    if [ -z "$ref" ]; then
        magick "$work/$1.png" -resize "${W}x$H^" -gravity center -extent "${W}x$H" \
            -strip -quality 85 "$root/docs/screenshots/$1.jpg"
        echo "wrote docs/screenshots/$1.jpg"
    else
        mkdir -p "$out/$1"
        mv "$work/$1.png" "$out/$1/$side-$take.png"
    fi
}

# scene <name>: shoots a scene of tools/screenshots.py's.
scene() {
    wanted "$1" && play "$1" || return 0
    shoot "$1" python3 "$root/tools/screenshots.py" "$prog" "$dir" "$1" "$work/$1.png"
}

# editor <name> <map> <camera> <ids to inspect>
editor() {
    wanted "$1" || return 0
    shoot "$1" "$editor" "$game" "$2" --camera "$3" --inspect "$4" \
        --screenshot "$work/$1.png"
}

scenes() {
    for name in $listed; do
        scene "$name"
    done
    editor berlin-editor '(2v2)Berlin' 0.235,0.26,70,0.785,0.75 12193
}

# Every scene there is to shoot, and a check that those named are among them.
listed=$(python3 "$root/tools/screenshots.py" ${ref:+--compare})
for name; do
    case " $(echo $listed) berlin-editor " in
    *" $name "*) ;;
    *)
        echo "$name isn't a scene to shoot here; there's" $listed berlin-editor >&2
        exit 2
        ;;
    esac
done

# build <checkout> [cargo options...]
build() {
    checkout=$1
    shift
    cargo build --release -p aa -p k2 -p tgeditor --manifest-path "$checkout/Cargo.toml" "$@"
}

# Stops if any scene couldn't be shot, saying which and from what.
check() {
    if [ -n "$failed" ]; then
        echo "couldn't shoot$failed from $1" >&2
        exit 1
    fi
}

if [ -z "$ref" ]; then
    build "$root"
    bin=$root/target/release
    editor=$bin/tgeditor
    mkdir -p "$root/docs/screenshots"
    scenes
    check "this checkout"
    exit 0
fi

# The pixels two frames differ in, ignoring small changes of colour.
differ() {
    n=$(magick compare -metric AE -fuzz 2% "$1" "$2" null: 2>&1 | cut -d' ' -f1)
    case $n in
    '' | *[!0-9.e+-]*)
        echo "can't compare $1 with $2" >&2
        exit 1
        ;;
    esac
    echo "$n"
}

takes=${TAKES:-2}
out=$root/target/screenshots-compare
rm -rf "$out"
mkdir -p "$out"
build "$root"
# Forgets worktrees earlier runs were stopped before removing.
git -C "$root" worktree prune
git -C "$root" worktree add --quiet --detach "$work/base" "$ref"
# The ref builds into a target of its own, kept so later comparisons only
# rebuild what changed.
build "$work/base" --target-dir "$root/target/compare-base"
for side in new base; do
    case $side in
    new) bin=$root/target/release checkout=$root ;;
    base) bin=$root/target/compare-base/release checkout=$work/base ;;
    esac
    editor=$bin/tgeditor
    take=1
    while [ "$take" -le "$takes" ]; do
        log=$out/$side-$take.log
        echo "shooting $side, take $take of $takes"
        scenes >"$log" 2>&1
        check "$side (see $log)"
        take=$((take + 1))
    done
done

# A scene matches if some shot from each build is as close as two shots from
# the same build can be.
printf '%-16s %10s %10s\n' scene noise differs
status=0
for dir in "$out"/*/; do
    name=$(basename "$dir")
    noise=0
    closest=
    for a in "$dir"*.png; do
        after=false
        for b in "$dir"*.png; do
            if $after; then
                n=$(differ "$a" "$b")
                case $(basename "$a")/$(basename "$b") in
                base-*/new-*)
                    if [ -z "$closest" ] || awk "BEGIN { exit !($n < $closest) }"; then
                        closest=$n
                        pair_a=$a
                        pair_b=$b
                    fi
                    ;;
                *) noise=$(awk "BEGIN { print ($n > $noise) ? $n : $noise }") ;;
                esac
            fi
            [ "$b" != "$a" ] || after=true
        done
    done
    if awk "BEGIN { exit !($closest <= $noise) }"; then
        verdict=same
    else
        verdict="DIFFERENT: see target/screenshots-compare/$name/diff.png"
        magick compare -fuzz 2% "$pair_a" "$pair_b" -compose src "$dir/diff.png" 2>/dev/null || true
        status=1
    fi
    printf '%-16s %10s %10s  %s\n' "$name" "$noise" "$closest" "$verdict"
done
exit $status
