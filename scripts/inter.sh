#!/usr/bin/env bash
# Makes the two files of Inter in crates/wstack-look/fonts from the npm package
# @fontsource-variable/inter 6.0.1, unpacked in $1: the weights 400 to 700 and the letters of
# Central Europe. It needs `pip install fonttools brotli`.
set -euo pipefail
from=$1/files
to=$(dirname "$0")/../crates/wstack-look/fonts
work=$(mktemp -d)
trap 'rm -r "$work"' EXIT
make() { # the file there, the file here, its letters
  fonttools varLib.instancer "$from/$1" wght=400:700 -o "$work/font.ttf"
  pyftsubset "$work/font.ttf" --unicodes="$3" --layout-features='*' --flavor=woff2 --output-file="$to/$2"
}
# The letters are those of `INTER` and `INTER_MORE` in src/page/sheet.rs.
make inter-latin-opsz-normal.woff2 inter-latin-400-700.woff2 \
  U+0020-00FF,U+0152-0153,U+2000-206F,U+20AC,U+2122,U+2191,U+2193,U+2212
make inter-latin-ext-opsz-normal.woff2 inter-latin-ext-400-700.woff2 \
  U+0100-0151,U+0154-017F,U+0218-021B,U+1E9E
