#!/bin/sh
# Writes the headers that the engine's C and Metal share with its Blood: ./b headers. Expects the compiler in $1.
#
# It builds a copy without the C and Objective-C of the host: that includes these headers, so it may not compile until
# they are new.
set -eu
blood=$1
root=$PWD
work="$root/build/headers"
mkdir -p "$work/pkg" "$work/app"
# Without the tests, nothing in it comes from outside this repository.
rsync -a --delete --exclude '*_tests.blood' pkg/ui pkg/abi "$work/pkg/"
find "$work/pkg" -name package.blood -exec sed -i '' -e '/^ *c_sources:/d' -e '/^ *test_deps:/d' {} +
{
    echo 'Workspace {'
    echo '    members: ["app", "pkg/*", "pkg/ui/*"]'
    grep '^ *toolchain:' workspace.blood
    echo '}'
} >"$work/workspace.blood"
cat >"$work/app/package.blood" <<'END'
Package {
    name: "headers"
    entry: "headers.main"
    deps: [Dep { name: "ui", allow_ffi: true }]
}
END
cat >"$work/app/main.blood" <<'END'
namespace headers

fn main() needs { std.sys.Fs } fails { std.sys.IoError } {
    std.sys.write_text("ui_host_abi_gen.h", ui.host_abi_c_header())?
    std.sys.write_text("ui_types.h", ui.engine.abi_c_header())?
    std.sys.write_text("ui_types.metal.inc", ui.engine.abi_metal_header())?
}
END
cd "$work"
"$blood" run --release headers.main
put() {
    if cmp -s "$1" "$root/$2"; then return; fi
    cp "$1" "$root/$2"
    echo "wrote $2"
}
put ui_host_abi_gen.h pkg/ui/ui_host_abi_gen.h
put ui_types.h pkg/ui/mac/ui_types.h
put ui_types.metal.inc pkg/ui/mac/ui_types.metal.inc
echo "ok: headers"
