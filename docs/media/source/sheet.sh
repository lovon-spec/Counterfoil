#!/bin/sh
# Preview four moments of a plate as one 2x2 contact sheet, without building
# the GIF:  ./sheet.sh plate2-pad.html 1.5 5 9.5 13
# Prints the path of the sheet, which goes to a temporary folder.
set -e
here=$(cd "$(dirname "$0")" && pwd)
page="$1"; shift
dir=$(mktemp -d)
node "$here/render.mjs" "$here/$page" "$dir" --times "$(echo "$@" | tr ' ' ',')" >/dev/null
set -- $(ls "$dir"/t*.png | sed "s|.*/t||" | sort -n | sed "s|^|$dir/t|")
ffmpeg -v error -y -i "$1" -i "$2" -i "$3" -i "$4" \
  -filter_complex "[0][1][2][3]xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0,scale=1920:-1" "$dir/sheet.png"
echo "$dir/sheet.png"
