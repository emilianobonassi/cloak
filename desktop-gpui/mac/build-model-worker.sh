#!/bin/sh
# Local development helpers. The three supported engines use the original worker sources.
# Usage: build-model-worker.sh <absolute-output-dir> <checkout-containing-pinned-llama.cpp> llama|nano|vmlx
set -eu
cd "$(dirname "$0")/../.."
root=$PWD
out=$1
vendor=$2
engine=$3
project="$engine-worker"
stage="$out/$engine-src"
mkdir -p "$stage/$project" "$stage/rewriter-kit" "$stage/reference"
cp -R "$project/Package.swift" "$project/Sources" "$stage/$project/"
cp -R rewriter-kit/Package.swift rewriter-kit/Sources "$stage/rewriter-kit/"
sed "s|sh.regents.cloak.[^<]*|sh.regents.cloak.dev.t.$engine|" "$project/Info.plist" > "$stage/$project/Info.plist"
# RewriterKit decodes the full list. Include the pins and their file sources for the selected engine.
python3 - "$stage/reference/models.json" "$engine" <<'PY'
import json, sys
with open("reference/models.json") as source:
    catalog = json.load(source)
catalog["models"] = [m for m in catalog["models"] if m.get("engine", "llama") in {"llama",sys.argv[2]}]
with open(sys.argv[1], "w") as output:
    json.dump(catalog, output)
PY
product="cloak-worker-$engine"
case "$engine" in
    llama)
        product=cloak-rewriter-llama
        mkdir -p "$stage/llama-worker/.llama" "$stage/reference/src"
        cp reference/rewrite-reply.gbnf reference/details-reply.gbnf "$stage/reference/"
        ln -sfn "$vendor/reference/src/llama.cpp" "$stage/reference/src/llama.cpp"
        ln -sfn "$vendor/llama-worker/.llama/lib" "$stage/llama-worker/.llama/lib"
        ;;
    nano)
        ln -sfn "$root/$project/Tests" "$stage/$project/Tests"
        cp nano-worker/presets/inkling-safe.json "$out/"
        ;;
    vmlx)
        cp vmlx-worker/Package.resolved "$stage/$project/"
        ;;
esac
cd "$stage/$project"
nice -n 10 lockf -k /tmp/cloak-build.lock swift build --product "$product" -c release -j 2
cp ".build/release/$product" "$out/cloak-devt-$engine"
if [ "$engine" = vmlx ]; then
    ditto .build/release/mlx-swift_Cmlx.bundle "$out/mlx-swift_Cmlx.bundle"
fi
codesign --force --sign - --identifier "sh.regents.cloak.dev.t.$engine" --entitlements "$root/desktop-gpui/mac/model.entitlements" "$out/cloak-devt-$engine"
